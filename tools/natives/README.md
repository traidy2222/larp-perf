# Naming the title's hidden natives

The title registers 6,817 natives (`mod natives dump` in larp writes them, hash
and handler offset, to `%LOCALAPPDATA%\larp\data\natives-<build>.txt`); the
community list names about 1,815. These tools help name the rest.

- **Order:** within a block, handlers lie in alphabetical order of their real
  names, so an unnamed native's name falls between its named neighbours'.
  Names the community made up (starting with `_`) don't count as anchors.
- `survey_natives.py` (run inside the headless IDA query server, with
  `natives-ns.tsv` beside it): for every handler, the argument slots it reads,
  whether it returns, the internal functions it calls and its decompile's
  first lines -> `natives-survey.jsonl`. About 2 minutes.
- `match_names.py`: candidate names for each unnamed run from RDR2's list
  (and GTA V's if given), by that order -> `natives-guesses.tsv`.

Order alone is not proof (a block holds several namespaces, and RDR2 has
names VI dropped): each name is checked against the handler's arguments and
what it calls, then tried in the game (`mod call <hash> ...`), before it goes
into `crates/larp-mod-api/natives/ours.json`.

## Signatures and subsystems

- `sigs.py` (idaq server): reads each handler's machine code for the
  argument slots it loads and how: `i` 32-bit int, `f` float, `b` byte,
  `q` 64-bit (pointer, string, 64-bit hash, or half a guid), `v` 16 bytes
  (a vector or a guid), `?` not read. Plus what it writes back. Output:
  `natives-sigs.tsv` (hash, offset, name, args, result), kept here.
  Checked on known natives: APPLY_DAMAGE_TO_PED `q q i i v i i`,
  SET_ENTITY_COORDS `v v i i i i f`, GET_ENTITY_COORDS `v i -> v`.
- `users.py` (idaq server): `natives_using(func, depth)` lists the
  natives whose handlers reach an internal function. Start from a named
  native's worker (or a global it uses) to find its unnamed siblings: the
  anim-dictionary store gave PLAY_ENTITY_SCRIPTED_ANIM and the anim natives;
  USE_PARTICLE_FX_ASSET's state gave six unnamed particle starters.

## Found so far (IDA; live test pending)

These are in `crates/larp-mod-api/natives/ours.json` with `"tested": false`
(the generated docs say "Not live-tested"), under made-up `_` names:
`_START_PARTICLE_FX_*` (GRAPHICS) and `_GIVE_WEAPON_TO_PED` (WEAPON). Also
there, refining the database's layouts: the INVENTORY, ITEMDATABASE and
PERSCHAR natives of the appearance work. When one passes a `mod call` test,
drop its `"tested": false`, fix its comment and rerun `gen.py`.
Not added (a guess): 1BA1123A4512B84D (0x3e84a90, `i q -> q`), which the
scripts call at load with a 64-bit item id.

| hash | offset | what | args |
|---|---|---|---|
| 98DF1D7AC33CD18C | 3C16E50 | particle effect, looped, at a place; returns its handle | fx hash, pos, rot, scale, flip x/y/z, ?, int |
| 4F8D9BFB6F7973B3 | 3C16F00 | same, on an entity (with a bone/index) | fx hash, entity, int, offset, rot, scale, ... |
| 5841BD5608DDAE5F | 3C16FD0 | same, on an entity | fx hash, entity, offset, rot, scale, ... |
| AEF262DAD70A4BA1 | 3C178A0 | one-shot particle effect at a place (returns 0) | as 98DF... |
| 57CE79C1E5D77DA6 | 3C17950 | one-shot, on an entity with a bone/index | as 4F8D... |
| ECCBF9DEA3198DF7 | 3C17A30 | one-shot, on an entity | as 5841... |
| CAC8B3FE410DB19E | 4A87E00 | gives a ped a weapon (same core as the weapon-collection native), returns the weapon | ped, weapon hash, ammo, u64, int |

## Replication (surveyed 2026-12-08)

- The build has no net-object layer to switch on: the ownership, migration and
  "is networked" natives are stubs (marked STUB in `ours.json`).
- Decorators (per-entity values with a "networked" flag) work live. The flag is
  stored but nothing here sends it, so sixm would have to replicate decorators
  itself. Registration is locked in free roam until B6D82EB7FC834996 is called.
- Unnamed handlers 4c14430..4c146b0 build and send telemetry events
  (title+0x1894C10): not replication.
- Unnamed handlers 4c15560..4c15e50 work on one object at
  `*(*(title+0xAAE3818))` (+162112, +164104, +164192): looks like the respawn /
  spawn-point settings around NETWORK_SPAWN_CONFIG_*. Not named yet.
