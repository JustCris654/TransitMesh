# Data licences

TransitMesh is free software under the [GNU General Public License v3.0](../LICENSE). This licence covers the code. You supply the maps and timetables for your deployment. If you make the service available to others or share images of its results, you must comply with each publisher's terms.

## Timetables

Each graph serves a timetable dataset called a feed. Configure the graph with that feed's licence and attribution.

```bash
tm-graph --feed-id longwy --licence-name "Licence Ouverte 2.0" \
  --licence-url https://www.etalab.gouv.fr/licence-ouverte-open-licence/ \
  --attribution "TGL, réseau de transport du Grand Longwy" ...
```

The core, which plans journeys across feeds, returns this information in `GET /info` and `GetInfo`. Each entry in `feeds` includes the feed's licence. The `attributions` list contains the credits to display. The web app shows these credits at the bottom of its side panel. Display them in your own client too.

If you omit the licence name, the graph reports "not stated". If you omit the attribution, the graph uses the publisher's name from the feed or, if absent, the first agency's name.

Check the terms of each real-time source separately. The timetable licence may cover only scheduled data. If a publisher provides no licence, ask for permission before using the data.

## Street and parking data

The street network and parking facilities come from [OpenStreetMap](https://www.openstreetmap.org/copyright), under the [Open Database License](https://opendatacommons.org/licenses/odbl/1-0/). The core automatically includes `© OpenStreetMap contributors` followed by the licence abbreviation as the first entry in `attributions`.

## Shared vehicles

Supply a licence and attribution for each vehicle sharing system listed in [`TM_SHARING_FILE`](more-data.md#shared-bicycles-scooters-and-cars). Clients can retrieve these details with `ListSharingSystems`.

## Modified feeds

Many licences, including Creative Commons Attribution, require you to disclose modifications. If you clip a feed or edit its contents, add a note such as "modified" to the attribution. Records that the importer skips during loading do not count as a modification.

The [Italian example deployments](deploy.md#italian-example-deployments) use the licences and attributions in the [`feeds/` catalogues](../feeds/README.md).
