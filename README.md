# BikeStripper

A [Vodka](https://github.com/skuza-oss/vodka) mod for GTA VI (Xbox build 1.0.2.1) that adds two options to the bike mod shops:

- **No Mirrors**: takes the mirrors off.
- **No Plate**: takes off the plate along with its holder, the plate light, the reflector and the rear indicators that hang off the plate frame.

![A sport bike with No Mirrors and No Plate](docs/screenshot.png)

Both cost $15 by default (labor), set in `BikeStripper.ini`.

**No Plate** is on the bikes whose shops have a *plate position* option (mostly sport and dirt bikes). Bikes that only have cosmetic plate options, such as the scooters and cruisers, don't get it. **No Mirrors** is on every bike with a mirrors option:

| Bike | No Mirrors | No Plate |
|---|---|---|
| Alvino V1, SFB 1000, Principe Lectro, Carbon RS, Double T, Esskey, Nightblade | yes | yes |
| Manchez, Avarus, Zombie | yes, but likely no change (no stock mirrors) | yes |
| Sanchez, Cliffhanger | yes, but likely no change (no stock mirrors) | likely no change (their plate is not a separate part of the bike) |
| Ragno, Sovereign 107, FCR, Nimbe | yes | no plate position option |
| Aphid, Enduro, Blazer 4 | yes, but likely no change (no stock mirrors) | no plate position option |

Tested in game: Alvino V1, Double T and Principe Lectro (both options), Ragno and Sovereign 107 (No Mirrors). The other bikes get the same parts.

On the off-road bikes the stock look most likely has no mirrors (their mirror options add mirrors rather than replace stock ones), so there "Stock" already means no mirrors.

## Install

1. Download `BikeStripper-<version>.zip` from [Releases](../../releases).
2. Put `BikeStripper.dll` and `BikeStripper.ini` in Vodka's `mods` folder.
3. Start the game. The options are in the mirrors and plate position menus of any shop that customizes bikes.

`BikeStripper.log` next to the DLL says what the mod did, and when.

## Settings

`BikeStripper.ini`, next to the DLL:

```ini
[prices]
no_mirrors = 15
no_plate = 15
```

Prices are in dollars (0 = free). Saving the file changes them in a running game.

## Removing the mod

Removing the mod is safe. A save only records which shop item a bike has fitted. Without the mod that item no longer names a part, so the bike shows its stock mirrors and plate again, and you can still change them in a shop.

## How it works

The mod changes only data, never the game's code:

- It adds two parts to the game's part catalog. Each one fits nothing and hides bones of the stock bike instead.
- It sells them through two cut item entries that no one can buy in the stock game (interior stitching colours).
- It gives those items a name, the shop camera of the mirrors and plate menus, and a price.
- It adds both parts to every bike's kit.

The game loads and unloads the text table that holds the option names, so the mod adds the names again each time the table appears.

The parts are in place within a fraction of a second of the game loading its data, before the save spawns your vehicles, so a bike saved with "No Mirrors" or "No Plate" loads that way.

The mod checks the game's code before it does anything. On any other game version it writes a line to `BikeStripper.log` and changes nothing.

## Building

Needs Rust (stable, edition 2024) on Windows:

```
cargo test --release
cargo build --release
```

The DLL is at `target/release/BikeStripper.dll`. `install.ps1` tests and builds it, then copies it into `..\..\Vodka\mods`.

portwatch-verify-enkmvpiceqle
