# Farms

Every town and hamlet (not lake villages) has one fenced farm outside its
walls, a farm hut in the yard, a cart track to a gate and a crop store.

## Where things live
- `src/farms.rs`: placement and layout (`plan`, `layout`), cell lookups
  (`tile_at`, `build_at`, `farm_at`, `farms_in`), the cache.
- `src/farms/life.rs`: the calendar. Crop rotation per field (`cycle`),
  the jobs of a day (`jobs`), each farmer's day as timed segments
  (`day_plan`, cached), what a tile looks like (`look`), where a farmer
  is (`farmer_at`), what the store received (`deposited`).
- `src/farms/ledger.rs`: memberships, fees, allowance, takes. The only
  saved farm state (`SaveData::farms`).
- `src/crops.rs`: 30 crops (form, season, climate, growth days, value,
  bait effect).
- `src/farmers.rs`: farmers as `Walker`s (`Kind::Farmer`, `chore`).
- `src/iso/crops.rs`: drawing (fields, props, beasts, store, farmer kit).
- `src/app/farms.rs`: farm clock, store menu, weekly notices, talk.

## Rules that matter
- Generation order: farms sit between rivers and roads. Farms read
  settlements, water, mountains, wells, portals and higher-ranked
  neighbours' farms; roads read farm boxes as walls; trees read
  `farms::clears`. Farms never read roads (no cycle, no raster cost).
- Rival order is (hash, ax, ay): the higher settlement places first.
- `farms_near` skips `y > 0`; `layout` rejects any farm reaching y > 0.
- Gate lanes (`in_lane`) keep fences out of road aprons and stubs.
- Everything visible is a pure function of the farm clock
  (`World::farm_clock`, game minutes = play secs / 6) and the seed. No
  per-tile state. The store's stock is `deposited` minus ledger takes
  within `KEEP_DAYS`.
- Pace: a farmer's per-tile times stretch up to 2.2x on light days so
  work fills the day; critical jobs always finish. Storms and rain >= 0.8
  keep him indoors except for critical jobs and feeding.
- A week is 7 game days (16.8 real hours). Fee due at week start; a
  membership lapses when a whole week passes unpaid.

## Economy (see `ledger::terms`)
- Allowance = 12% of `weekly_yield`, clamped 10..90 units.
- Fee = 80% of the allowance's sale value, rounded up to 5, min 20.
  Levy by list position: 1.0, 1.0, 1.0, 1.35, 1.8 (4th and 5th cost
  more than they sell for). Crops as bait are worth about 3x sale.
- Default seed: hamlets 40-80 valu for 13-21 units; towns 65-345 valu
  for 24-85 units.

## Stills and tests
- `iso::tests::dump_view` takes `FISHCLI_FARM_DAY`; it prints farmers,
  render time and farm triangle counts. `FISHCLI_NO_FARMS` hides farms.
- `farms::tests::find_farms` (ignored) lists farms with terms.
- `farms::life::tests::print_farmer_day` (ignored, `FISHCLI_FARM`) prints
  a day's schedule for picking stills.

## Hooks in shared files (marked `FARM HOOK`)
- `iso.rs`: `walker_folk` Farmer arm and `work`, object-pass cull and
  `crops::cell`, walker `crops::gear`, store/hut arms, farm track colour.
- `wayfarer.rs`: `Walker::chore`, `Kind::Farmer`.
- `villagers.rs`: villagers keep off fields and farm paths.
