# Streets and vehicles

The core has one street network, built from an extract of OpenStreetMap when it starts. It serves walks, the links between stops, and rides on shared vehicles. This page has the ideas; the rules, limits and measurements are in the [README of the core](../../core/README.md#street-network).

## The network

The map has a node wherever a street bends. A search cares only about the places where there is a choice, so the core keeps junctions as vertices and stores the bends in between as the shape of an edge. For a region with some large towns that turns 15.7 million nodes into 2.3 million vertices and 3.0 million edges, and the way on the map stays exact.

One network serves everybody. Each edge says in 10 bits who may use it, in which direction and how fast, next to its length in the same 32-bit word. A search for a bicycle and one for a car read the same data with other eyes.

Names, stairs, crossings and bridges are kept apart, because only the directions for a walk need them.

## Walks

Three kinds of walk come from two classic algorithms:

- from a point to **all stops** in reach, with Dijkstra and a limit on the distance. This finds the first and the last stops of a journey;
- from every stop to **all other stops** within 1 km, the same way, computed for all stops at once when a planner is built. These are the changes;
- from one point to **one other**, with A*, for the direct walk and for the line of a walk on the map.

A walk is as long in one direction as in the other, at 1.3 m/s unless the request says otherwise.

A point is linked to the nearest street that is part of a large connected piece of the network. Courtyards and fenced platforms count only when there is nothing else near.

## Directions

With `walk_steps` a walk comes with instructions. The core sends data and no sentences: turn, direction, kind of way, name, position on the line. The client finds the words, in any language.

An instruction is there where somebody could go wrong. A side street that nobody would take makes none, otherwise a walk through a town would have forty. Sidewalks rarely have a name in OpenStreetMap, so they get the one of the street next to them, marked as such, so that a client can say "along" and not "into".

## Shared vehicles

The core reads public [GBFS](https://gbfs.org) systems itself. They belong to the streets, not to a timetable. One task for each system polls it, builds its new state aside and swaps it in, and a second one links the vehicles to the streets. A plan takes both states once and never waits for a poll.

A journey on a shared vehicle is a walk, a ride and a walk. One search looks at all vehicles at once: it starts from every vehicle that can be walked to, each with the time that the walk took, and lets the rider get off wherever the operator allows it. A search for each vehicle would do the same work hundreds of times.

The rules of the operators count: zones where a ride may not end or pass, stations that must have a free dock, the range that is left. Where an operator says nothing, a vehicle found on the street may be left on a street in the area of its system, and one found at a station goes back to a station.

## The traveller's own vehicle

The places to park come from OpenStreetMap too, in [a file of their own](../more-data.md#the-travellers-own-bicycle-or-car): stands for bicycles, park and rides, and public car parks beside a station. Every planner links them to its stops. A station or a landing stage without a stand on the map is still offered for a bicycle, with the remark that no place is known there, because most stations have none on the map and somebody will find a post.

Where riding is not allowed a bicycle is pushed, at walking speed, and the answer says on which stretches. Where even that is forbidden, by `bicycle:pushing=no` on the map or by an [area of the configuration](../configuration.md#areas-without-bicycles), the street does not exist for it.

A street for the vehicle has to be within 200 metres of where the way on it starts or ends. Otherwise the core does not guess a way over a canal or a field.

## What the network does not know

- Hills. A climb costs as much as a flat street.
- Forbidden turns. A car or a moped can be sent through one.
- Traffic, free places in a car park, and streets that close at certain hours.

It is a network for reaching a stop, and no navigation for drivers.
