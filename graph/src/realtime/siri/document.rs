//! SIRI documents as trees, in XML or in the JSON of SIRI Lite.
//!
//! An XML element becomes the JSON value that SIRI Lite servers write for it:
//! an object of its children, a list when a child repeats, a string when it has
//! only text, and `{"@xml:lang", "#text"}` when that text names its language.
//! An XML document is read one journey, vehicle or situation at a time.

use quick_xml::{
    escape::resolve_predefined_entity,
    events::{BytesStart, Event},
    Reader,
};
use serde_json::{json, Map, Value};

/// The elements handed out whole. What is above them is only structure.
const ITEMS: [&str; 3] = [
    "EstimatedVehicleJourney",
    "VehicleActivity",
    "PtSituationElement",
];
/// Real documents stay below 20.
const MAX_DEPTH: usize = 64;

/// Calls `each` with the name and content of every item. Returns `MoreData`: the server has more to
/// say at once.
pub fn read(body: &[u8], oldest: i64, mut each: impl FnMut(&str, &Value)) -> Result<bool, String> {
    // Some servers put a byte order mark before the JSON as well.
    let body = body.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(body);
    let mut more_data = false;
    let mut visit = |name: &str, value: &Value| {
        match name {
            "MoreData" => more_data |= is_true(value),
            "ResponseTimestamp" => {
                let timestamp =
                    text_of(value).and_then(|s| chrono::DateTime::parse_from_rfc3339(&s).ok());
                if timestamp.is_some_and(|t| t.timestamp() < oldest) {
                    return Err("the SIRI delivery is too old".into());
                }
            }
            "Status" => {
                if matches!(text_of(value).as_deref(), Some("false" | "0")) {
                    return Err("the server answered with Status false".to_string());
                }
            }
            _ => each(name, value),
        }
        Ok(())
    };
    if body.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'{') {
        let root: Value = serde_json::from_slice(body).map_err(|e| e.to_string())?;
        let delivery = get(&root, "Siri/ServiceDelivery").or(get(&root, "ServiceDelivery"));
        visit_json(delivery.ok_or("not a SIRI delivery")?, &mut visit)?;
    } else {
        visit_xml(body, &mut visit)?;
    }
    Ok(more_data)
}

type Visit<'a> = dyn FnMut(&str, &Value) -> Result<(), String> + 'a;

fn is_visited(name: &str) -> bool {
    ITEMS.contains(&name) || matches!(name, "MoreData" | "Status" | "ResponseTimestamp")
}

fn visit_json(parent: &Value, visit: &mut Visit) -> Result<(), String> {
    for (name, child) in parent.as_object().into_iter().flatten() {
        for value in list(child) {
            if is_visited(name) {
                visit(name, value)?;
                continue;
            }
            visit_json(value, visit)?;
        }
    }
    Ok(())
}

fn visit_xml(body: &[u8], visit: &mut Visit) -> Result<(), String> {
    let mut reader = Reader::from_reader(body);
    let mut open = 0;
    let (mut is_siri, mut is_delivery) = (false, false);
    loop {
        match reader.read_event().map_err(|e| e.to_string())? {
            Event::Start(start) => {
                let name = name_of(&start);
                is_siri |= name == "Siri";
                if !is_siri {
                    return Err(format!("not a SIRI document: it starts with <{name}>"));
                }
                if is_visited(&name) {
                    let value = element(&mut reader, &start, MAX_DEPTH)?;
                    visit(&name, &value)?;
                    continue;
                }
                is_delivery |= name == "ServiceDelivery";
                open += 1;
            }
            Event::Empty(start) => is_delivery |= name_of(&start) == "ServiceDelivery",
            Event::End(_) => open -= 1,
            Event::Eof if is_delivery && open == 0 => return Ok(()),
            Event::Eof if open == 0 => return Err("not a SIRI delivery".into()),
            Event::Eof => return Err("the document is cut off".into()),
            _ => {}
        }
    }
}

fn name_of(start: &BytesStart) -> String {
    String::from_utf8_lossy(start.local_name().as_ref()).into_owned()
}

/// The content of the element that `start` opened, up to its end.
fn element(reader: &mut Reader<&[u8]>, start: &BytesStart, depth: usize) -> Result<Value, String> {
    if depth == 0 {
        return Err("elements are nested too deep".into());
    }
    let mut children = Map::new();
    let mut text = String::new();
    loop {
        match reader.read_event().map_err(|e| e.to_string())? {
            Event::Start(child) => {
                let value = element(reader, &child, depth - 1)?;
                add_child(&mut children, name_of(&child), value);
            }
            Event::Empty(child) => add_child(&mut children, name_of(&child), Value::Null),
            Event::Text(part) => text += &part.decode().map_err(|e| e.to_string())?,
            Event::CData(part) => text += &part.decode().map_err(|e| e.to_string())?,
            Event::GeneralRef(entity) => {
                if let Some(c) = entity.resolve_char_ref().map_err(|e| e.to_string())? {
                    text.push(c);
                } else {
                    let name = entity.decode().map_err(|e| e.to_string())?;
                    text += resolve_predefined_entity(&name).unwrap_or_default();
                }
            }
            Event::End(_) => break,
            Event::Eof => return Err("the document is cut off".into()),
            _ => {}
        }
    }
    if !children.is_empty() {
        return Ok(Value::Object(children));
    }
    let lang = start.try_get_attribute("xml:lang").ok().flatten();
    Ok(match lang {
        Some(lang) => {
            json!({ "@xml:lang": String::from_utf8_lossy(&lang.value), "#text": text.trim() })
        }
        None => text.trim().into(),
    })
}

fn add_child(children: &mut Map<String, Value>, name: String, value: Value) {
    match children.get_mut(&name) {
        None => {
            children.insert(name, value);
        }
        Some(Value::Array(list)) => list.push(value),
        Some(first) => *first = Value::Array(vec![first.take(), value]),
    }
}

fn list(value: &Value) -> &[Value] {
    match value {
        Value::Array(list) => list,
        one => std::slice::from_ref(one),
    }
}

/// Everything at `path` (names separated by `/`), through every list on it.
pub fn all<'a>(value: &'a Value, path: &str) -> Vec<&'a Value> {
    path.split('/').fold(vec![value], |found, name| {
        let children = found
            .iter()
            .flat_map(|v| list(v))
            .filter_map(|v| v.get(name));
        children.flat_map(list).collect()
    })
}

/// The first value at `path`.
pub fn get<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    all(value, path).into_iter().next()
}

/// The text of the first value at `path`, unless it is empty.
pub fn text(value: &Value, path: &str) -> Option<String> {
    get(value, path).and_then(text_of)
}

/// Some SIRI Lite servers wrap every text: `{"value": "..."}`.
pub fn text_of(value: &Value) -> Option<String> {
    let text = match value {
        Value::String(text) => text.trim().to_string(),
        Value::Number(number) => number.to_string(),
        Value::Bool(flag) => flag.to_string(),
        Value::Object(map) => return map.get("#text").or(map.get("value")).and_then(text_of),
        Value::Array(list) => return list.first().and_then(text_of),
        Value::Null => return None,
    };
    Some(text).filter(|t| !t.is_empty())
}

pub fn flag(value: &Value, path: &str) -> bool {
    get(value, path).is_some_and(is_true)
}

fn is_true(value: &Value) -> bool {
    matches!(text_of(value).as_deref(), Some("true" | "1"))
}
