# Hollowreach assets

Every asset is **CC0 (public domain)**: free to use, modify and redistribute, with no attribution required. Credit is given anyway.

The binaries are not committed (about 150 MB at 1k). Fetch them with:

```sh
python3 games/hollowreach/scripts/fetch_assets.py          # downloads into games/hollowreach/assets/, checks md5s
python3 games/hollowreach/scripts/fetch_assets.py --check  # verify only
```

`assets.lock` pins every file's URL, size and md5. Without the assets, the game uses procedural stand-ins; tests and CI always do.

**Quaternius packs (manual):** itch.io asks for a free-or-paid choice, so download the free *Standard* glTF version of [Universal Base Characters](https://quaternius.com/packs/universalbasecharacters.html) and [Universal Animation Library](https://quaternius.com/packs/universalanimationlibrary.html). Unzip them into `games/hollowreach/assets/quaternius/universal-base-characters/` and `.../universal-animation-library/`.

| Kind | Asset | Author | Source | Used for |
|---|---|---|---|---|
| texture | Castle Brick 07 | Rob Tuytel | https://polyhaven.com/a/castle_brick_07 | cloister walls |
| texture | Church Bricks 03 | Rob Tuytel | https://polyhaven.com/a/church_bricks_03 | chapel walls, arches |
| texture | Monastery Stone Floor | Amal Kumar | https://polyhaven.com/a/monastery_stone_floor | cloister floor |
| texture | Mossy Stone Wall | Amal Kumar | https://polyhaven.com/a/mossy_stone_wall | ruined outer walls |
| texture | Cobblestone Floor 04 | Rob Tuytel | https://polyhaven.com/a/cobblestone_floor_04 | courtyards |
| texture | Dark Wooden Planks | Amal Kumar | https://polyhaven.com/a/dark_wooden_planks | scaffolds, doors |
| texture | Brown Mud Leaves 01 | Rob Tuytel | https://polyhaven.com/a/brown_mud_leaves_01 | graveyard ground |
| texture | Dark Rock | Amal Kumar | https://polyhaven.com/a/dark_rock | sinkhole walls |
| texture | Metal Grate Rusty | Rob Tuytel, Dimitrios Savva | https://polyhaven.com/a/metal_grate_rusty | foundry walkways |
| texture | Green Metal Rust | Rob Tuytel | https://polyhaven.com/a/green_metal_rust | foundry machinery |
| texture | Factory Brick | Rob Tuytel | https://polyhaven.com/a/factory_brick | foundry walls |
| texture | Concrete Floor Damaged 01 | Rob Tuytel | https://polyhaven.com/a/concrete_floor_damaged_01 | foundry floor |
| hdri | Abandoned Church | Sergej Majboroda | https://polyhaven.com/a/abandoned_church | cloister interiors (lighting) |
| hdri | Bellapais Abbey Ruins | Jarod Guest, Dimitrios Savva | https://polyhaven.com/a/bellapais_abbey_ruins | cloister courtyards |
| hdri | Roofless Ruins | Greg Zaal, Rico Cilliers | https://polyhaven.com/a/roofless_ruins | boss arena (Mother Mound) |
| hdri | Rogland Moonlit Night | Greg Zaal | https://polyhaven.com/a/rogland_moonlit_night | moonlit sky |
| hdri | Castle Zavelstein Cellar | Andreas Mischok | https://polyhaven.com/a/castle_zavelstein_cellar | foundry interiors |
| model | Gothic Statue | Benny Weimer | https://polyhaven.com/a/gothic_statue | cloister statues (some Bloom-grown) |
| model | Large Castle Door | Tina | https://polyhaven.com/a/large_castle_door | gates |
| model | Large Iron Gate | Josh Dean | https://polyhaven.com/a/large_iron_gate | arena gates |
| model | Brass Candleholders | Tina | https://polyhaven.com/a/brass_candleholders | altar candles (lights) |
| model | Wooden Candlestick | Josh Dean | https://polyhaven.com/a/wooden_candlestick | candles (lights) |
| model | Vintage Oil Lamp | Monsta3D | https://polyhaven.com/a/vintage_oil_lamp | Bram's lantern |
| model | Lantern 01 | Rajil Jose Macatangay | https://polyhaven.com/a/Lantern_01 | hanging lanterns (lights) |
| model | Treasure Chest | Rico Cilliers | https://polyhaven.com/a/treasure_chest | chests |
| model | Rock Moss Set 01 | Kless Gyzen | https://polyhaven.com/a/rock_moss_set_01 | rubble, cover |
| model | Boulder 01 | Rico Cilliers | https://polyhaven.com/a/boulder_01 | sinkhole rocks |
| model | Dead Tree Trunk | Rob Tuytel | https://polyhaven.com/a/dead_tree_trunk | graveyard trees |
| model | Root Cluster 01 | Jenelle van Heerden, Rico Cilliers | https://polyhaven.com/a/root_cluster_01 | Bloom growths |
| model | Root Cluster 02 | Jenelle van Heerden | https://polyhaven.com/a/root_cluster_02 | Bloom growths |
| model | Single Root | Jenelle van Heerden | https://polyhaven.com/a/single_root | Bloom tendrils |
| model | Wooden Crate 01 | James Ray Cock | https://polyhaven.com/a/wooden_crate_01 | clutter |
| model | Barrel_01 | Jorge Camacho | https://polyhaven.com/a/Barrel_01 | clutter |
| model | Wine Barrel 01 | James Ray Cock | https://polyhaven.com/a/wine_barrel_01 | cellars |
| model | Stone Fire Pit | Sebastian Platen | https://polyhaven.com/a/stone_fire_pit | shrines |
| model | Marble Bust 01 | Rico Cilliers | https://polyhaven.com/a/marble_bust_01 | shrines |
| model | Chandelier 01 | Kirill Sannikov | https://polyhaven.com/a/Chandelier_01 | chapel chandeliers |
| model | Caged Hanging Light | Ulan Cabanilla | https://polyhaven.com/a/caged_hanging_light | foundry lights |
| model | Overhead Crane | Timothy3D | https://polyhaven.com/a/overhead_crane | foundry set piece |
| model | Modular Industrial Pipes 01 | Jorge Camacho | https://polyhaven.com/a/modular_industrial_pipes_01 | foundry pipes |
| model | Ornate War Hammer | James Ray Cock, Ulan Cabanilla | https://polyhaven.com/a/ornate_war_hammer | Oda's hammer |
| model | Kite Shield | Ulan Cabanilla | https://polyhaven.com/a/kite_shield | husk shields |
| model | Ornate Medieval Mace | Ulan Cabanilla | https://polyhaven.com/a/ornate_medieval_mace | husk weapons |
| model | Antique Estoc | James Ray Cock, Ulan Cabanilla | https://polyhaven.com/a/antique_estoc | husk weapons |
| model | Wooden Axe | Ulan Cabanilla | https://polyhaven.com/a/wooden_axe | husk weapons |
| manual | quaternius/universal-base-characters | Quaternius | https://quaternius.com | rigged humanoids: the Pilgrims, the dead |
| manual | quaternius/universal-animation-library | Quaternius | https://quaternius.com | humanoid animations (same rig) |
