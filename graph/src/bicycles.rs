//! What the operator says of bicycles on board (`TM_BICYCLES`, contract 1.2).

use serde::Deserialize;
use tm_contract::{graph::Route, BicycleRule, BicycleState, Mode};

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Rule {
    /// Short names or ids.
    routes: Option<Vec<String>>,
    mode: Option<Mode>,
    state: BicycleState,
    note: Option<String>,
    source_url: String,
}

impl Rule {
    fn fits(&self, route: &Route) -> bool {
        let is_it = |name: &String| *name == route.route_id || Some(name) == route.short_name.as_ref();
        self.mode.is_none_or(|mode| mode == route.mode)
            && self.routes.as_ref().is_none_or(|routes| routes.iter().any(is_it))
    }
}

/// They hold also against the feed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rules(Vec<Rule>);

impl Rules {
    pub fn parse(json: &str) -> Result<Rules, String> {
        let rules = serde_json::from_str(json);
        rules.map(Rules).map_err(|e| format!("bicycles on board (TM_BICYCLES): {e}"))
    }

    /// The first rule that fits `route`.
    pub fn of(&self, route: &Route) -> Option<BicycleRule> {
        let rule = self.0.iter().find(|rule| rule.fits(route))?.clone();
        Some(BicycleRule {
            state: rule.state,
            note: rule.note,
            source_url: Some(rule.source_url),
        })
    }
}
