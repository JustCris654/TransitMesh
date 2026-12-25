# Licences of the data

TransitMesh is free software under the [GNU General Public License v3.0](../LICENSE). That licence covers the code. The project ships no timetables and no maps: you choose the data, and each file comes with the terms of its publisher. If other people can use your server, or see a picture made with it, these terms are yours to follow.

**Timetables.** Give every graph the licence and the credit of its feed:

```bash
tm-graph --feed-id longwy --licence-name "Licence Ouverte 2.0" \
  --licence-url https://www.etalab.gouv.fr/licence-ouverte-open-licence/ \
  --attribution "TGL, réseau de transport du Grand Longwy" ...
```

The core passes them on, in `GET /info` and in `GetInfo`: `feeds` has the licence of each network, `attributions` the lines to show. The web app shows them in the corner of its map, and an app of your own should show them too. Without these options a graph says that the licence is "not stated", and gives the publisher named in the timetable as the credit.

**The map.** The streets are data of [OpenStreetMap](https://www.openstreetmap.org/copyright), under the [Open Database License](https://opendatacommons.org/licenses/odbl/1-0/). The core puts `© OpenStreetMap contributors` first in `attributions` by itself. The parking places come from the same map.

**Shared vehicles.** Every system in the file of [`TM_SHARING_FILE`](more-data.md#shared-bicycles-scooters-and-cars) has a licence and a credit too. `ListSharingSystems` passes them on.

**Changed files.** Many licences, such as Creative Commons Attribution, ask you to say when you have changed the data. If you cut a feed or write into it, add that to its credit, for example "modified". What the reader leaves out while it loads a file is no change that you have made.

A licence for the timetable does not cover its real-time source by itself: look at the terms of both. And no licence at all means that you need to ask.

The [example with many networks](deploy.md#an-example-with-many-networks) takes the licences and credits of its feeds from the catalogs in [`feeds/`](../feeds/README.md).
