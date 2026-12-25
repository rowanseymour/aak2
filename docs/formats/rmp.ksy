meta:
  id: rmp
  title: Axis & Allies (2004) map
  file-extension: rmp
  license: MIT
  endian: le
  imports:
    - tgck
doc: |
  A map: a TGCK container whose sections hold the terrain, the placed
  objects, the players and the scripting, as the game saves its world.
  Payloads are packed with no alignment.

  The GWORLD section's first field, the world version, decides the layout
  of several other sections; each section's own version decides the rest.

  A saved game is the same kind of file, told apart by MAP_HEADER's
  `rules.map_type`. It has no MAPSTRINGS: wherever a map has a string id
  for text the player is shown, a save follows a non-empty id with that
  text, and it adds records only a game under way has.
  World coordinates run from 0 to (height-map side - 1) * 2, two units per
  height-map cell, with z up.
doc-ref: README.md
seq:
  - id: header
    type: tgck::header
  - id: payloads
    size: _io.size - _io.pos - header.section_count * 0x60
  - id: sections
    type: section
    repeat: expr
    repeat-expr: header.section_count
instances:
  world_version:
    value: gworld.version
  is_saved_game:
    value: map_header.rules.is_saved_game
  map_header:
    value: sections[map_header_index.index].body.as<section_body>.value.as<map_header>
  map_header_index:
    pos: 0
    size: 0
    type: find_section('MAP_HEADER', 0)
  gworld:
    value: sections[gworld_index.index].body.as<section_body>.value.as<gworld>
  gworld_index:
    pos: 0
    size: 0
    type: find_section('GWORLD', 0)
types:
  section:
    seq:
      - id: record
        type: tgck::section_record
    instances:
      body:
        value: 'record.is_compressed ? inflated_body : stored_body'
      stored_body:
        io: _root._io
        pos: record.offset
        size: record.len_stored
        type: section_body(record.name.value)
        if: not record.is_compressed
      inflated_body:
        io: _root._io
        pos: record.offset
        size: record.len_stored
        process: zlib
        type: section_body(record.name.value)
        if: record.is_compressed
  section_body:
    params:
      - id: name
        type: str
    seq:
      - id: value
        size-eos: true
        type:
          switch-on: name
          cases:
            '"MAP"': map_data
            '"MAP_HEADER"': map_header
            '"GWORLD"': gworld
            '"RULES"': world_rules
            '"TERRAIN"': terrain
            '"HEIGHT_MAP"': height_map(false)
            '"MOUNTAIN_HEIGHT_MAP"': height_map(true)
            '"IDMGR"': id_manager
            '"RESTRICTION_GROUPS"': restriction_groups
            '"TEAMS"': teams
            '"OBJECTIVES"': objectives
            '"KINGDOMS"': kingdoms
            '"USED_REQUIRED_OBJECTS"': thing_list('USED_REQUIRED_OBJECTS_INDEX')
            '"USED_REQUIRED_OBJECTS_INDEX"': thing_index
            '"DYNAMIC_THINGS"': thing_list('DYNAMIC_THINGS_INDEX')
            '"DYNAMIC_THINGS_INDEX"': thing_index
            '"TRIGGERS"': triggers
            '"DENIZEN_GROUPS"': denizen_groups
            '"SUN"': sun
            '"UPDATABLES"': updatables
            '"MISC_DATA"': misc_data
            '"MAPSTRINGS"': map_strings
            _: undecoded
  find_section:
    doc: The index of the first section named `name` at or after `i`.
    params:
      - id: name
        type: str
      - id: i
        type: u4
    instances:
      index:
        value: '(_root.sections[i].record.name.value == name ? i : next.index).as<u4>'
      next:
        pos: 0
        size: 0
        type: find_section(name, i + 1)
        if: _root.sections[i].record.name.value != name

  # Building blocks.
  string:
    seq:
      - id: len
        type: u2
        doc: In UTF-16 code units.
      - id: value
        type: str
        size: len * 2
        encoding: UTF-16LE
  strings:
    seq:
      - id: num_items
        type: u4
      - id: items
        type: string
        repeat: expr
        repeat-expr: num_items
  u4s:
    seq:
      - id: num_items
        type: u4
      - id: items
        type: u4
        repeat: expr
        repeat-expr: num_items
  f4s:
    seq:
      - id: num_items
        type: u4
      - id: items
        type: f4
        repeat: expr
        repeat-expr: num_items
  vec2:
    seq:
      - id: x
        type: f4
      - id: y
        type: f4
  vec3:
    seq:
      - id: x
        type: f4
      - id: y
        type: f4
      - id: z
        type: f4
  amount:
    doc: A quantity of a resource, such as `money` or `ammo`.
    seq:
      - id: resource
        type: string
      - id: amount
        type: f4
  string_u4:
    seq:
      - id: name
        type: string
      - id: value
        type: u4
  amounts:
    seq:
      - id: num_items
        type: u4
      - id: items
        type: amount
        repeat: expr
        repeat-expr: num_items
  string_u4s:
    seq:
      - id: num_items
        type: u4
      - id: items
        type: string_u4
        repeat: expr
        repeat-expr: num_items
  flag:
    doc: A byte that is 0 or 1.
    seq:
      - id: value
        type: u1
        valid:
          max: 1

  undecoded:
    seq:
      - id: data
        size-eos: true

  # Small sections.
  map_data:
    doc: MAP, the map resource's data version.
    seq:
      - id: data_version
        type: u4
        valid: 0
  gworld:
    doc: GWORLD, the game's world state.
    seq:
      - id: version
        type: u4
        valid:
          max: 28
        doc: The world version, which other sections' layouts follow.
      - id: rng_seed
        type: u4
      - id: game_ticks
        type: u4
        doc: Ticks the game has run; 0 in every shipped map.
      - id: game_time_begin
        type: f4
        doc: The game time at the start of the last tick.
      - id: game_time_end
        type: f4
        doc: The game time at the end of the last tick.
      - id: game_time_per_tick
        type: f4
        doc: Seconds.
      - id: next_player_id
        type: u4
      - id: next_camera_id
        type: u4
        if: version >= 4
        doc: The number the editor gives the next camera it names (`camera_3`).
      - id: next_area_id
        type: u4
        if: version >= 4
        doc: The number the editor gives the next area it names (`area_4`).
      - id: next_structure_queue_item_id
        type: u4
        if: version >= 27
      - id: map_status
        type: u4
        if: version >= 5
        doc: 0 unverified, 1 repaired, 2 verified; a mission only starts on a verified map.
      - id: mission_state
        type: u4
        if: version >= 7
        doc: 0 not started, 1 running, 2 won.
  misc_data:
    doc: |
      MISC_DATA, world state that fits nowhere else. The game reads it from
      this section from world version 18; every shipped map is newer.
    seq:
      - id: num_used_names
        type: u4
      - id: used_names
        type: string_u4
        repeat: expr
        repeat-expr: num_used_names
        doc: |
          Names handed out from the game's name lists, so none is given
          twice: the list's id and the name's index in it.
      - id: pre_cutscene_game_speed
        type: f4
        doc: The speed to go back to when a cutscene ends.
      - id: active_weather
        type: string
        doc: A weather id; empty for none.
      - id: ui_script_listens
        type: strings
        if: _root.world_version >= 24
        doc: The UI script events triggers listen for.
      - id: has_game_counter
        type: flag
        if: _root.world_version >= 28
      - id: game_counter
        type: game_counter
        if: _root.world_version >= 28 and has_game_counter.value == 1
  game_counter:
    doc: The countdown a trigger shows on screen.
    seq:
      - id: start_time
        type: f4
        doc: The game time it was started at.
      - id: duration
        type: f4
        doc: Seconds it counts down from.
  denizen_groups:
    doc: |
      DENIZEN_GROUPS, the sorties under way: planes sent out together from a
      building to attack, defend, scout, escort or deliver.
    seq:
      - id: num_groups
        type: u4
      - id: groups
        type: sortie
        repeat: expr
        repeat-expr: num_groups
  sortie:
    seq:
      - id: id
        type: u4
        doc: What plane minds and buildings name it by.
      - id: version
        type: u4
        valid:
          max: 2
      - id: planes
        type: u4s
        doc: Thing ids of its planes.
      - id: middle
        type: vec3
        doc: The middle of its group's formation places, unused once it's out.
      - id: old
        type: u4
        if: version == 0
        doc: Ignored by the game.
      - id: jobs
        type: u4
        doc: |
          What it was sent to do, a bit each: 0x10 attack, 0x20 defend,
          0x40 recon, 0x80 escort, 0x100 delivery by runway.
      - id: home
        type: u4
        doc: The thing id of its home building.
      - id: escort
        type: u4
        doc: The id of the escort sent with it; 0 for none.
      - id: target
        type: u4
        if: version >= 2
        doc: A sally's target's thing id.
      - id: target_kind
        type: s4
        if: version >= 2
        doc: What sort of thing that is, 0 to 7; -1 for none.
  map_strings:
    doc: |
      MAPSTRINGS, the map's string table: text in `.tgi` syntax mapping the
      string ids other sections use (map name, objectives, ...) to text. A
      saved game has none.
    seq:
      - id: text
        type: str
        size-eos: true
        encoding: windows-1252
  sun:
    doc: SUN, the map's light, and the screen effects scripts drive.
    seq:
      - id: version
        type: u4
        valid:
          max: 2
        doc: 1 or 2 in shipped maps.
      - id: updatable
        type: updatable
        doc: Registered only while a fade runs; -1 otherwise.
      - id: direction
        type: vec3
        doc: The unit vector the light travels along.
      - id: diffuse
        type: vec3
        doc: As in `Templates/template_sun.tgi`.
      - id: ambient
        type: vec3
      - id: specular
        type: vec3
      - id: target_diffuse
        type: vec3
        doc: The colours above fade toward these.
      - id: target_ambient
        type: vec3
      - id: target_specular
        type: vec3
      - id: color_fade_time
        type: f4
        doc: Seconds left in the colour fade.
      - id: dimmer
        type: f4
        doc: A brightness multiplier.
      - id: target_dimmer
        type: f4
      - id: dimmer_fade_time
        type: f4
        doc: Seconds left in the dimmer fade.
      - id: last_update_time
        type: f4
        doc: The game time of the last fade step; -1 before any.
      - id: letterbox
        type: overlay
        if: version >= 1
        doc: The cinematic black bars.
      - id: screen_fade
        type: overlay
        if: version >= 1
  overlay:
    doc: A screen effect scripts turn on and off.
    seq:
      - id: enabled
        type: flag
      - id: start
        type: f4
        doc: The game time it was turned on or off at; ignored in version 1.
      - id: duration
        type: f4
        doc: Seconds it takes to come or go; ignored in version 1.

  # The bookkeeping of the simulation.
  id_manager:
    doc: |
      IDMGR, the game's object ids: a 16-bit slot, with the slot's
      generation in the top 16 bits so a reused slot gets a fresh id.
    seq:
      - id: version
        type: u4
        valid: 0
      - id: next_slot
        type: u4
        doc: Where the search for a free slot starts.
      - id: num_generations
        type: u4
        doc: The highest slot ever used.
      - id: capacity
        type: u4
        valid: 0x10000
      - id: generations
        type: u2
        repeat: expr
        repeat-expr: num_generations
        doc: Each slot's generation, which goes up when its object is removed.
  updatables:
    doc: |
      UPDATABLES, the queues that schedule objects' updates. The game reads
      it from world version 11.
    seq:
      - id: count
        type: u4
        doc: How many updatables the world has; ids run up to it.
      - id: delayed
        type: update_queue
        repeat: expr
        repeat-expr: 2
        doc: Ring buffers of ticks, each slot holding the updates due then.
      - id: periodic
        type: update_queue
        repeat: expr
        repeat-expr: 3
        if: _root.world_version >= 22
        doc: One slot per tick of a period of 1, 16 and 80 ticks.
  update_queue:
    seq:
      - id: version
        type: u4
        valid: 0
      - id: current_slot
        type: u4
      - id: num_slots
        type: u4
      - id: slots
        type: update_slot
        repeat: expr
        repeat-expr: num_slots
  update_slot:
    seq:
      - id: num_updates
        type: u4
      - id: updates
        type: update
        repeat: expr
        repeat-expr: num_updates
  update:
    seq:
      - id: updatable_id
        type: s4
      - id: argument
        type: u4
        doc: Passed to the updatable when the update runs.

  # Terrain.
  height_map:
    doc: |
      HEIGHT_MAP holds the ground's height at each vertex, or the water
      surface's at water vertices. MOUNTAIN_HEIGHT_MAP has the same layout
      and holds the depth of the bed below the water (negative).
    params:
      - id: is_mountain
        type: bool
    seq:
      - id: version
        type: u4
        doc: 1.
      - id: min
        type: f4
        doc: -10.
      - id: max
        type: f4
        doc: 10.
      - id: default
        type: f4
      - id: resolution_bits
        type: u4
        doc: |
          The vertex spacing it was made with, as a power of two: 1 for 2
          world units. The game refuses a map made with another spacing than
          its own.
      - id: num_vertices
        type: u4
        doc: side * side, a square; side is 257 on standard maps.
      - id: heights
        type: f4
        repeat: expr
        repeat-expr: num_vertices
        doc: Row-major.
      - id: layer
        type: u1
        repeat: expr
        repeat-expr: num_vertices
        doc: In HEIGHT_MAP non-zero marks water; all 0 in MOUNTAIN_HEIGHT_MAP.
      - id: cutscene_mode
        type: flag
        if: is_mountain and _root.world_version >= 10
        doc: The world's flag for being mid-cutscene, saved here; 0 in every shipped map.
  terrain:
    doc: |
      TERRAIN, the ground's type per tile. Tiles are the cells between
      height-map vertices, so a side has one fewer.
    seq:
      - id: version
        type: u4
        valid:
          max: 7
        doc: 6 or 7 in shipped maps.
      - id: resolution_bits
        type: u4
        doc: |
          The tile size it was made with, as a power of two: 1 for 2 world
          units square. The game refuses a map made with another size than
          its own.
      - id: biome
        type: string
        doc: E.g. `temperate_grassland`.
      - id: names
        type: strings
        doc: Terrain type ids, e.g. `temperate_grass03`, which tiles index.
      - id: num_tiles
        type: u4
        doc: side * side, a square.
      - id: tile_size
        type: u4
        valid: '(version >= 7 ? 8 : (version >= 5 ? 6 : (version == 4 ? 4 : 2)))'
      - id: tiles
        type: tile(version)
        size: tile_size
        repeat: expr
        repeat-expr: num_tiles
        doc: Row-major.
      - id: ai_map
        type: ai_map
        if: version >= 2
        doc: The AI's analysis of the map, which the game can rebuild.
      - id: shore_mesh
        type: shore_mesh
        if: version >= 6
  tile:
    doc: |
      Version 7 widens the terrain index and reorders the fields; versions
      before 6 end early.
    params:
      - id: version
        type: u4
    seq:
      - id: terrain_v7
        type: u2
        if: version >= 7
      - id: terrain_old
        type: u1
        if: version < 7
      - id: flags_old
        type: u1
        if: version < 7
      - id: seen_by
        type: u2
        if: version >= 4
        doc: |
          The kingdoms that have explored it, as for a placement's
          `seen_by`; only some map types keep it.
      - id: water_body
        type: u1
        if: version >= 5
        doc: The water body id; 0 for dry land. It matches HEIGHT_MAP's layer.
      - id: padding
        type: u1
        if: version >= 5
        doc: |
          Never read. Version 7 maps hold 0; some version 6 maps hold leftover
          bytes, mostly in the first rows.
      - id: flags_v7
        type: u1
        if: version >= 7
      - id: unused
        type: u1
        if: version >= 7
        doc: Never read; the game writes 0 when it saves a map.
    instances:
      terrain:
        value: 'version >= 7 ? terrain_v7 : terrain_old'
        doc: The index into the TERRAIN names.
      flags:
        value: 'version >= 7 ? flags_v7 : flags_old'
        doc: |
          Bits 0-3; the game recomputes bits 4-6 from the terrain's group.
          Bit 0 marks the tile closed (`docs/spec/terrain.toml`, rule
          `closed-tile-flag`).
  ai_map:
    doc: |
      The map cut into rectangular blocks of tiles, grouped into regions
      for the AI's path finding.
    seq:
      - id: version
        type: u4
        valid: 0
      - id: has_data
        type: flag
      - id: num_regions
        type: u4
        if: has_data.value == 1
      - id: regions
        type: ai_region
        repeat: expr
        repeat-expr: num_regions
        if: has_data.value == 1
      - id: num_blocks
        type: u4
        if: has_data.value == 1
      - id: blocks
        type: ai_block
        repeat: expr
        repeat-expr: num_blocks
        if: has_data.value == 1
        doc: They cover every tile once.
  ai_region:
    seq:
      - id: version
        type: u4
        valid: 0
      - id: center
        type: vec2
        doc: In world units.
      - id: num_neighbors
        type: u4
      - id: neighbors
        type: ai_neighbor
        repeat: expr
        repeat-expr: num_neighbors
        doc: The regions whose blocks touch this one's.
  ai_neighbor:
    seq:
      - id: region
        type: u4
      - id: distance
        type: f4
        doc: Between the two regions' centers.
  ai_block:
    seq:
      - id: version
        type: u4
        valid: 0
      - id: region
        type: u4
        doc: The region it belongs to.
      - id: area
        type: u4
        doc: |
          The connected stretch of land or water it's in; every block of a
          region shares it.
      - id: sides
        type: ai_block_side
        repeat: expr
        repeat-expr: 4
        doc: Top, right, bottom and left.
    instances:
      min_y:
        value: sides[0].bound
      max_x:
        value: sides[1].bound
      max_y:
        value: sides[2].bound
      min_x:
        value: sides[3].bound
  ai_block_side:
    seq:
      - id: bound
        type: u2
        doc: The block's first or last row or column on this side, inclusive.
      - id: num_links
        type: u4
      - id: links
        type: ai_block_link
        repeat: expr
        repeat-expr: num_links
        doc: The blocks across this side.
  ai_block_link:
    seq:
      - id: version
        type: u4
        valid: 0
      - id: min_x
        type: u2
        doc: The span of this block's edge tiles that the other block touches, inclusive.
      - id: max_x
        type: u2
      - id: min_y
        type: u2
      - id: max_y
        type: u2
      - id: block
        type: u4
  shore_mesh:
    doc: |
      Triangles over the tiles along the water's edge, where the ground
      crosses the water level; empty in most shipped maps.
    seq:
      - id: version
        type: u4
        valid: 0
      - id: num_points
        type: u4
      - id: points
        type: vec2
        repeat: expr
        repeat-expr: num_points
        doc: In world units.
      - id: num_corners
        type: u4
      - id: corners
        type: u4
        repeat: expr
        repeat-expr: num_corners
        doc: Indices into the points, three per triangle.
      - id: num_tiles
        type: u4
      - id: tiles
        type: shore_tile
        repeat: expr
        repeat-expr: num_tiles
  shore_tile:
    seq:
      - id: x
        type: u4
      - id: y
        type: u4
      - id: first_corner
        type: u4
      - id: last_corner
        type: u4
        doc: Inclusive; the tile's triangles run from the first corner to here.

  # The map header and rules.
  map_header:
    doc: MAP_HEADER, what a map offers before it's loaded.
    seq:
      - id: version
        type: u4
        valid:
          min: 4
          max: 7
      - id: rules
        type: world_rules
      - id: parameters
        type: world_parameters(rules.is_saved_game)
      - id: header_version
        type: u4
        doc: The version again, so that it travels with the header.
      - id: checksum
        type: u4
        doc: 0 in a saved map; the game fills it in when it launches one.
      - id: name
        type: string
        doc: A string id, defined in MAPSTRINGS.
      - id: name_text
        type: string
        if: rules.is_saved_game and name.len != 0
        doc: In a saved game, the text `name` stood for (see `is_saved_game`).
      - id: description
        type: string
        doc: A string id, defined in MAPSTRINGS.
      - id: description_text
        type: string
        if: rules.is_saved_game and description.len != 0
        doc: In a saved game, the text `description` stood for (see `is_saved_game`).
      - id: size
        type: f4
        repeat: expr
        repeat-expr: 2
        if: version >= 7
        doc: Width and height in world units.
      - id: build
        type: f4
        doc: The build number of the game that saved it.
      - id: version_number
        type: u4
        doc: '`app_version` as a number, two decimal digits a part: 30100 for 0.3.1.0.'
      - id: app_version
        type: string
        doc: The version of the game that saved it, e.g. `0.3.1.0`.
      - id: app_id
        type: string
        doc: The game the map is for, `A&A`; the game refuses maps for another.
      - id: edition
        type: string
        doc: The edition of the game that saved it, e.g. `North America AA Dev`.
      - id: unused
        type: u1
        doc: Kept and saved again, but never read; 0 in every shipped map.
      - id: path
        type: string
        doc: The map's path when it was saved.
      - id: campaign
        type: string
        doc: The campaign a saved game belongs to; empty for none.
      - id: campaign_mission
        type: s4
        if: version >= 6
        doc: The mission's index in that campaign; -1 for none.
      - id: saved
        type: u8
        doc: When the map was saved, a Windows FILETIME.
      - id: players
        type: player(version)
        repeat: until
        repeat-until: _.present.value == 0
        doc: Ends with an absent entry.
      - id: creator
        type: world_creator
  player:
    params:
      - id: version
        type: u4
    seq:
      - id: present
        type: flag
      - id: ai
        type: flag
        if: present.value == 1
        doc: The computer plays it.
      - id: kingdom
        type: string
        if: present.value == 1
      - id: name
        type: string
        if: present.value == 1
      - id: local
        type: flag
        if: present.value == 1 and version >= 5
        doc: It's the player on the machine that saved the map.
  world_creator:
    doc: |
      What the editor generated the map from. Its rules and parameters are
      a second copy of the header's, the same in every shipped map.
    seq:
      - id: class_name
        type: string
        valid:
          expr: _.value == 'KKC_WorldCreator'
      - id: version
        type: u4
        valid: 3
      - id: rules
        type: world_rules
      - id: parameters
        type: world_parameters(_parent.rules.is_saved_game)
      - id: size
        type: f4
        repeat: expr
        repeat-expr: 2
      - id: biome
        type: string
      - id: weather
        type: string
        doc: Empty for none.
      - id: seed
        type: u4
  world_rules:
    doc: |
      The game options a map is played with. RULES holds the rules the world
      plays by; every shipped map's match its header's.
    seq:
      - id: version
        type: u4
        valid: 4
      - id: map_type
        type: u4
        doc: |
          What the file is: 0 a playable map, 1 a cutscene, 2 a saved game
          (a skirmish or any single map), 3 a film, 4 a World War II battle
          saved part-way, 5 the World War II campaign map saved, 6 a
          scripted-campaign mission saved part-way. Only MAP_HEADER's copy
          says so; RULES' stays 0 in a save.
      - id: game_type
        type: string
      - id: num_rules
        type: u4
      - id: rules
        type: rule
        repeat: expr
        repeat-expr: num_rules
    instances:
      is_saved_game:
        value: map_type == 2 or map_type == 4 or map_type == 5 or map_type == 6
  rule:
    seq:
      - id: name
        type: string
      - id: locked
        type: flag
        doc: The map fixes it, so players can't change it.
      - id: type
        type: u4
        enum: rule_type
        valid:
          expr: _.to_i <= 3
      - id: bool_value
        type: flag
        if: type == rule_type::bool
      - id: int_value
        type: s4
        if: type == rule_type::int
      - id: float_value
        type: f4
        if: type == rule_type::float
      - id: choice_value
        type: u4
        if: type == rule_type::choice
        doc: The index of one of the rule's choices.
  world_parameters:
    doc: The sides a map is set up with.
    params:
      - id: saved
        type: bool
    seq:
      - id: version
        type: u4
        valid:
          min: 11
          max: 13
      - id: num_teams
        type: u4
      - id: teams
        type: team_setup(saved)
        repeat: expr
        repeat-expr: num_teams
      - id: num_kingdoms
        type: u4
      - id: kingdoms
        type: kingdom_setup(version, saved)
        repeat: expr
        repeat-expr: num_kingdoms
  team_setup:
    params:
      - id: saved
        type: bool
    seq:
      - id: name
        type: string
      - id: display_name
        type: string
      - id: display_name_text
        type: string
        if: saved and display_name.len != 0
        doc: In a saved game, the text `display_name` stood for (see `is_saved_game`).
  kingdom_setup:
    params:
      - id: version
        type: u4
      - id: saved
        type: bool
    seq:
      - id: name
        type: string
      - id: independent
        type: flag
      - id: nation
        type: string
      - id: faction
        type: string
      - id: color
        type: string
      - id: handicap
        type: string
      - id: display_name
        type: string
      - id: display_name_text
        type: string
        if: saved and display_name.len != 0
        doc: In a saved game, the text `display_name` stood for (see `is_saved_game`).
      - id: color_markup
        type: string
        if: version >= 12
        doc: Text markup in the kingdom's colour.
      - id: ai
        type: string
        doc: The strategic AI that plays it, if set.
      - id: required
        type: flag
        doc: It must be in the game.
      - id: playable
        type: flag
        doc: A human may play it.
      - id: team
        type: string
      - id: objectives
        type: strings
      - id: technologies
        type: strings
        doc: Technologies it starts with.
      - id: merge_into
        type: string
        doc: The kingdom it merges into; empty for none.
      - id: actors
        type: strings
        doc: Actor templates it starts with besides the map's.
      - id: removed
        type: flag
        doc: It's removed when the game starts.
      - id: ai_controlled
        type: flag
        doc: The strategic AI plays it until a human takes it.
      - id: resources
        type: amounts
        if: version >= 13
        doc: Bonus stockpiles.

  # Objectives and triggers.
  objectives:
    doc: OBJECTIVES, the goals a map sets its kingdoms, which triggers then give, complete or fail.
    seq:
      - id: num_objectives
        type: u4
      - id: objectives
        type: objective
        repeat: expr
        repeat-expr: num_objectives
      - id: next_number
        type: u4
        doc: |
          Above every objective's number in shipped maps, even where higher
          ones were deleted, so presumably what the editor numbers the next.
  objective:
    seq:
      - id: version
        type: u4
        valid: 0
      - id: name
        type: string
        doc: E.g. `objective_0`, by which triggers and kingdoms refer to it.
      - id: text
        type: string
        doc: A string id; the same as the name in every shipped map.
      - id: text_text
        type: string
        if: _root.is_saved_game and text.len != 0
        doc: In a saved game, the text `text` stood for (see `is_saved_game`).
      - id: primary
        type: flag
        doc: Shown with the primary objectives rather than the optional ones.
  triggers:
    doc: |
      TRIGGERS, the map's scripting. Each trigger waits for any of its
      events, checks its conditions and then runs its effects.
    seq:
      - id: version
        type: u4
        valid:
          min: 4
          max: 5
      - id: next_id
        type: u4
        doc: The id the next new trigger gets.
      - id: num_triggers
        type: u4
      - id: triggers
        type: trigger
        repeat: expr
        repeat-expr: num_triggers
      - id: num_variables
        type: u4
      - id: variables
        type: variable
        repeat: expr
        repeat-expr: num_variables
        doc: Named values that triggers can set and compare.
      - id: legacy_string
        type: string
        if: version == 4
        doc: Read and ignored by the game.
      - id: legacy_value
        type: u4
        if: version == 4
        doc: Read and ignored by the game.
      - id: unused_strings
        type: strings
        if: version >= 5
        doc: Kept and saved again, but never read; empty in every shipped map.
  int_value:
    seq:
      - id: value
        type: u4
  float_value:
    seq:
      - id: value
        type: f4
  variable:
    seq:
      - id: name
        type: string
      - id: value
        type: f4
  trigger:
    seq:
      - id: version
        type: u4
        valid: 4
      - id: id
        type: u4
        doc: By which `mi_trigger` parameters refer to it.
      - id: all_conditions
        type: u4
        valid:
          max: 1
        doc: |
          1 if every condition must hold for the effects to run, 0 if any one
          is enough.
      - id: active
        type: flag
        doc: Whether it starts out listening for its events.
      - id: repeats
        type: flag
        doc: Whether it stays active after running its effects.
      - id: activation_time
        type: f4
        doc: The game time it was last activated.
      - id: name
        type: string
      - id: comment
        type: string
        doc: The map author's note.
      - id: next_element
        type: u4
        doc: The id the trigger's next new element gets.
      - id: events
        type: trigger_elements
      - id: conditions
        type: trigger_elements
      - id: effects
        type: trigger_elements
  trigger_elements:
    seq:
      - id: num_elements
        type: u4
      - id: elements
        type: trigger_element
        repeat: expr
        repeat-expr: num_elements
  trigger_element:
    doc: |
      An instance of a template the game defines by name, such as
      `actor_enters_area`.
    seq:
      - id: version
        type: u4
        valid:
          min: 2
          max: 3
      - id: name
        type: string
        doc: The template's name.
      - id: id
        type: u4
        doc: Unique within its trigger.
      - id: num_parameters
        type: u4
      - id: parameters
        type: parameter
        repeat: expr
        repeat-expr: num_parameters
  parameter:
    seq:
      - id: version
        type: u4
        valid: 4
      - id: kind
        type: string
        doc: What it is, e.g. `ma_actor`.
      - id: source
        type: string
        doc: |
          Where its value comes from, e.g. `mi_actor_named`, which decides
          how the value is stored. Sources the game doesn't know store none.
      - id: set
        type: flag
        doc: Whether a value was given; the editor shows a placeholder otherwise.
      - id: value
        type:
          switch-on: source.value
          cases:
            '"mi_int"': int_value
            '"mi_compare"': int_value
            '"mi_actor_any"': int_value
            '"mi_actor_id"': int_value
            '"mi_actor_condition"': int_value
            '"mi_actor_event"': int_value
            '"mi_kingdom_any"': int_value
            '"mi_kingdom_all"': int_value
            '"mi_kingdom_id"': int_value
            '"mi_kingdom_condition"': int_value
            '"mi_kingdom_event"': int_value
            '"mi_hero_random"': int_value
            '"mi_area"': int_value
            '"mi_camera"': int_value
            '"mi_boolean"': int_value
            '"mi_state"': int_value
            '"mi_trigger"': int_value
            '"mi_actor_data_any"': int_value
            '"mi_difficulty_level_map"': int_value
            '"mi_fixed"': float_value
            '"mi_location"': vec3
            '"mi_variable"': string
            '"mi_actor_named"': string
            '"mi_kingdom_named"': string
            '"mi_hero_named"': string
            '"mi_objective"': string
            '"mi_ability"': string
            '"mi_animation"': string
            '"mi_technology"': string
            '"mi_command"': string
            '"mi_vfx"': string
            '"mi_sound"': string
            '"mi_speech"': string
            '"mi_music"': string
            '"mi_actor_data_named"': string
            '"mi_organization_data"': string
            '"mi_unit_data"': string
            '"mi_building_data"': string
            '"mi_transported_actor_data"': string
            '"mi_sai_data"': string
            '"mi_flare_data_location"': string
            '"mi_flare_data_actor"': string
            '"mi_string"': string
            '"mi_localized_string"': string
            '"mi_difficulty_level_specified"': string
            '"mi_weather"': string
            '"mi_sun"': string
            '"mi_script_command"': string
            '"mi_cutscene"': string
            '"mi_formation"': string
            '"mi_resource"': string
        doc: |
          An integer, or the id or index of what the source names; a fixed
          number; a location; or a name or string id.
      - id: value_text
        type: string
        if: |
          _root.is_saved_game and source.value == "mi_localized_string"
            and value.as<string>.len != 0
        doc: In a saved game, the text a localized string's id stood for.

  # Teams, kingdoms and restriction groups.
  restriction_groups:
    doc: |
      RESTRICTION_GROUPS, what the teams set to each group may build and
      research, as set in the editor.
    seq:
      - id: version
        type: u4
        valid: 0
      - id: next_number
        type: u4
        doc: What the editor numbers the next group it creates.
      - id: num_groups
        type: u4
      - id: groups
        type: restriction_group
        repeat: expr
        repeat-expr: num_groups
  restriction_group:
    seq:
      - id: version
        type: u4
        valid: 4
      - id: name
        type: string
        doc: E.g. `restriction_group_0003`, by which teams refer to it.
      - id: number
        type: u4
        doc: The number in its name.
      - id: display_name
        type: string
        doc: A string id; the same as the name in every shipped map.
      - id: display_name_text
        type: string
        if: _root.is_saved_game and display_name.len != 0
        doc: In a saved game, the text `display_name` stood for (see `is_saved_game`).
      - id: allowed_actors
        type: strings
        doc: Actor templates.
      - id: allowed_technologies
        type: strings
      - id: required_actors
        type: strings
      - id: required_technologies
        type: strings
  teams:
    doc: |
      TEAMS, the sides kingdoms join, sharing victory. Relations are listed
      by the position of the kingdom or team they're with.
    seq:
      - id: num_teams
        type: u4
      - id: teams
        type: team(_index)
        repeat: expr
        repeat-expr: num_teams
  team:
    params:
      - id: index
        type: u4
    seq:
      - id: present
        type: flag
      - id: head
        type: thing_head(5)
        if: present.value == 1
      - id: version
        type: u4
        valid:
          max: 1
        if: present.value == 1
      - id: index_again
        type: u4
        valid: index
        if: present.value == 1
        doc: The team's position, which the game requires.
      - id: display_name
        type: string
        if: present.value == 1
        doc: A string id.
      - id: display_name_text
        type: string
        if: present.value == 1 and _root.is_saved_game and display_name.len != 0
        doc: In a saved game, the text `display_name` stood for (see `is_saved_game`).
      - id: kingdom_relations
        type: u4s
        if: present.value == 1
      - id: team_relations
        type: u4s
        if: present.value == 1
      - id: restriction_group
        type: string
        if: present.value == 1 and version >= 1
  kingdoms:
    doc: |
      KINGDOMS, the players, human or AI, and the independent powers such
      as neutral civilians. Relations are listed by the position of the
      kingdom or team they're with; a kingdom's relation to itself is 0.
    seq:
      - id: num_majors
        type: u4
        doc: How many kingdoms are major, that is not independent.
      - id: num_kingdoms
        type: u4
      - id: kingdoms
        type: kingdom_slot(_index)
        repeat: expr
        repeat-expr: num_kingdoms
  kingdom_slot:
    params:
      - id: index
        type: u4
    seq:
      - id: present
        type: flag
      - id: kingdom
        type: kingdom(index)
        if: present.value == 1
  kingdom:
    params:
      - id: index
        type: u4
    seq:
      - id: thing
        type: actor_thing(4)
        doc: Its actor holds only a Properties component, with no properties.
      - id: updatable_version
        type: u4
        valid: 1
        if: _root.world_version >= 22
      - id: updatable_id
        type: s4
        if: _root.world_version >= 22
      - id: version
        type: u4
        valid:
          min: 13
          max: 20
        doc: Earlier versions are undecoded.
      - id: index_again
        type: u4
        valid: index
        doc: The kingdom's position, which the game requires.
      - id: major_index
        type: s4
        doc: Its position among the major kingdoms; -1 if independent.
      - id: independent
        type: u4
        doc: 1 if independent.
      - id: name
        type: string
      - id: name_text
        type: string
        if: _root.is_saved_game and name.len != 0
        doc: In a saved game, the text `name` stood for (see `is_saved_game`).
      - id: color
        type: string
      - id: relations
        type: relations
        doc: To each kingdom, by position.
      - id: resources
        type: amounts
        doc: Stockpiles.
      - id: team
        type: u4
        doc: The team's thing id; 0 for none.
      - id: team_relations
        type: relations
        doc: To each team, by position.
      - id: use_default_stockpile
        type: flag
        doc: Whether the mission's start replaces the stockpiles with the game's default amount.
      - id: recruits_version
        type: u4
        valid: 1
      - id: num_recruits
        type: u4
      - id: recruits
        type: kingdom_recruit
        repeat: expr
        repeat-expr: num_recruits
        doc: The units it may recruit again; none in a shipped map.
      - id: current_recruit
        type: s4
        doc: The position in `recruits` of the one recovering now; -1 for none.
      - id: has_faction
        type: u1
      - id: faction
        type: faction
        if: has_faction != 0
        doc: The commander, set on campaign maps and chosen in the lobby otherwise.
      - id: nation
        type: string
        doc: The nation id, e.g. `nation_gbr`; empty when chosen in the lobby.
      - id: objectives
        type: string_u4s
        doc: Its objectives' states by objective name; 0 active, 1 completed, 2 failed.
      - id: outcome
        type: u4
        doc: 0 still playing, 1 won, 2 lost.
      - id: start_technologies
        type: strings
        if: version >= 14
        doc: Technologies it's given when the mission starts.
      - id: num_properties
        type: u4
      - id: properties
        type: property(0)
        repeat: expr
        repeat-expr: num_properties
        doc: |
          Shared properties it has, such as technologies, laid out as in an
          actor's Properties component without the class, which is 0.
      - id: required
        type: flag
        doc: It must be in the game.
      - id: playable
        type: flag
        doc: A human may play it.
      - id: ai_profile
        type: string
        doc: The strategic AI that plays it, e.g. `ger_sai`; empty for none.
      - id: restriction_group
        type: string
        doc: The restriction group it's in; empty for none.
      - id: stats
        type: kingdom_stats
        if: independent == 0
      - id: num_saved_groups
        type: u4
      - id: saved_groups
        type: saved_group
        repeat: expr
        repeat-expr: num_saved_groups
      - id: instance_numbers
        type: string_u4s
        if: version >= 15
        doc: The next instance number by actor template.
      - id: used_badges
        type: u4s
        if: version >= 16
      - id: default_victory_condition
        type: flag
        if: version >= 17
        doc: Whether the usual victory check applies, which triggers can turn off.
      - id: resigned
        type: flag
        if: version >= 18
      - id: city_ratio_victory
        type: flag
        if: version >= 19
        doc: Its team won by holding the share of cities the rules require.
      - id: bonus_stockpile
        type: amounts
        if: version >= 20
        doc: Amounts added to the stockpiles when the mission starts.
  kingdom_recruit:
    doc: A unit a kingdom may recruit again.
    seq:
      - id: kind
        type: u4
        valid:
          max: 1
        doc: 0 a named unit, recruitable once at a time; 1 a counted one.
      - id: version
        type: u4
        valid: 0
      - id: template
        type: string
      - id: available
        type: flag
        doc: Whether it may be recruited now.
      - id: named
        type: named_recruit
        if: kind == 0
      - id: counted_version
        type: u4
        valid: 0
        if: kind == 1
      - id: count
        type: u4
        if: kind == 1
        doc: How many more may be recruited.
  named_recruit:
    doc: |
      A hero or a unit given by a trigger. Only the entry recovering heals,
      at its template's resupply rate, and is available again once whole.
    seq:
      - id: version
        type: u4
        valid:
          max: 2
      - id: unit
        type: u4
        doc: Its thing id while it's on the map.
      - id: organization
        type: u4
        if: version >= 1
        doc: The thing id of the organization it serves in.
      - id: experience
        type: f4
      - id: old
        type: u1
        if: version == 0
        doc: Ignored by the game.
      - id: health
        type: f4
        doc: As a share of full.
      - id: unused
        type: u4
        if: version >= 2
  relations:
    seq:
      - id: num_items
        type: u4
      - id: items
        type: u4
        enum: relation
        repeat: expr
        repeat-expr: num_items
  faction:
    doc: A kingdom's commander and the state of their abilities.
    seq:
      - id: name
        type: string
        doc: The faction id, e.g. `montgomery`.
      - id: version
        type: u4
        valid: 0
      - id: experience
        type: f4
        doc: The commander's experience, which abilities cost.
      - id: num_abilities
        type: u4
      - id: abilities
        type: ability
        repeat: expr
        repeat-expr: num_abilities
  ability:
    doc: The state of a commander's or an actor's ability.
    seq:
      - id: version
        type: u4
        valid:
          max: 1
      - id: use_count
        type: u4
      - id: last_used
        type: f4
        doc: The game time it was last used; -1000 or the lowest f4 for never.
      - id: unused1
        type: u4
        doc: Never used; 0 in every shipped map.
      - id: usable
        type: u1
        doc: |
          Whether the actor may use it now: 0 while it lacks one of the
          ability's required properties or is outside its required experience
          levels, when using it is refused. The game works it out again as
          those change; 1 in every shipped map.
      - id: active_targets
        type: u4s
        if: version >= 1
        doc: The things it's acting on.
  saved_group:
    doc: A selection of units the player saved, to recall with a key.
    seq:
      - id: version
        type: u4
        valid: 0
      - id: name
        type: string
        doc: Its digits are the group's number.
      - id: display_name
        type: string
        doc: The name it's shown by, "Group N" in the player's language.
      - id: ids
        type: u4s
        doc: The actors' thing ids.
      - id: grouped
        type: flag
        doc: Whether the units move together as one group.
      - id: group_thing
        type: u4
        doc: The thing that leads them when they do.
  kingdom_stats:
    doc: A kingdom's statistics, which the score screen and graph show.
    seq:
      - id: favorites
        type: favorites
      - id: totals
        type: totals
      - id: num_snapshots
        type: u4
      - id: snapshots
        type: snapshot
        repeat: expr
        repeat-expr: num_snapshots
        doc: Taken every 60 seconds of game time, for the score graph.
      - id: time_since_snapshot
        type: f4
        doc: Seconds toward the next snapshot.
  favorites:
    doc: |
      Tallies from which the game picks the kingdom's favourite unit, hero,
      building, enemy and, from version 2, organization: a list per
      category by template, then from version 1 a list per category by
      thing id.
    seq:
      - id: version
        type: u4
        valid:
          max: 2
      - id: by_template
        type: template_tallies(version)
        repeat: expr
        repeat-expr: 'version >= 2 ? 5 : 4'
      - id: by_id
        type: id_tallies
        repeat: expr
        repeat-expr: 'version >= 2 ? 5 : 4'
        if: version >= 1
  template_tallies:
    params:
      - id: version
        type: u4
    seq:
      - id: num_items
        type: u4
      - id: items
        type: template_tally(version)
        repeat: expr
        repeat-expr: num_items
  template_tally:
    params:
      - id: version
        type: u4
    seq:
      - id: template
        type: string
      - id: value_v0
        type: u4
        if: version == 0
        doc: Ignored by the game.
      - id: value
        type: f4
        if: version >= 1
  id_tallies:
    seq:
      - id: num_items
        type: u4
      - id: items
        type: id_tally
        repeat: expr
        repeat-expr: num_items
  id_tally:
    seq:
      - id: id
        type: u4
      - id: value
        type: f4
  totals:
    doc: |
      Running totals: each resource's total production, ten slots in the
      game's resource order (`money`, `ammo`, `oil`, then the unit and
      building limits provided and consumed), then a counter per statistic
      in the order of the ids in the game's `Scoring/Scoring.tgi`
      (`TRIBUTE_GIVEN`, `TRIBUTE_RECEIVED`, ...). Version 0 leaves out the
      statistics from `CITIES_CAPTURED` to `FACTION_ABILITIES_USED` and
      `CITIES_OWNED`. The slots of the counts the game works out live (the
      `..._OWNED` ones) hold leftover memory.
    seq:
      - id: version
        type: u4
        valid:
          max: 1
      - id: values
        type: f4
        repeat: expr
        repeat-expr: 'version >= 1 ? 66 : 60'
  snapshot:
    doc: A sample for the score graph.
    seq:
      - id: version
        type: u4
        valid: 0
      - id: totals
        type: totals
      - id: values
        type: f4
        repeat: expr
        repeat-expr: 21
        doc: Each resource's rate, ten slots; the hero inventory's size; then the scores.

  # Things: the placed objects.
  thing_index:
    doc: |
      DYNAMIC_THINGS_INDEX or USED_REQUIRED_OBJECTS_INDEX, the size of each
      record in the matching thing list.
    seq:
      - id: data_version
        type: u4
        valid: 0
      - id: num_records
        type: u4
      - id: record_sizes
        type: u4
        repeat: expr
        repeat-expr: num_records
  thing_list:
    doc: |
      DYNAMIC_THINGS, the objects placed on the map, or
      USED_REQUIRED_OBJECTS, which no shipped map has any of. The game reads
      the latter from world version 25.
    params:
      - id: index_name
        type: str
    seq:
      - id: data_version
        type: u4
        valid: 0
      - id: version
        type: u4
        valid: 11
      - id: records
        type: thing
        size: index.record_sizes[_index]
        repeat: expr
        repeat-expr: index.num_records
    instances:
      index:
        value: _root.sections[index_at.index].body.as<section_body>.value.as<thing_index>
      index_at:
        pos: 0
        size: 0
        type: find_section(index_name, 0)
  thing_head:
    doc: What every saved object's record starts with.
    params:
      - id: class_wanted
        type: s4
        doc: The class the context requires, or -1 for any.
    seq:
      - id: template
        type: string
        doc: The template's name, e.g. `temperate_trees`, `start_loc`.
      - id: class_id
        type: u4
        enum: thing_class
        valid:
          expr: class_wanted < 0 or _.to_i == class_wanted
        doc: The kind of object, which decides the rest of the record.
      - id: id
        type: u4
      - id: version
        type: u4
        valid: 2
      - id: name
        type: string
        doc: The name scripts refer to it by; empty for most.
      - id: created_at
        type: f4
        doc: The game time it was made at, in seconds; 0 in shipped maps.
      - id: position
        type: vec3
      - id: facing
        type: vec3
        doc: A unit vector in x and y; cameras add their tilt in z.
      - id: flags
        type: u4
        doc: |
          Bit 3 marks things placed automatically rather than by hand, such
          as scenery scattered with painted terrain, shoreline waves and
          random maps' placements; moving one clears it. Bit 2 marks a thing
          no player commands (`docs/spec/saved-games.toml`, rule
          `load-uncommanded`), so only saved games set it. The other bits of
          the low byte are clear in shipped maps. Bits 8-25 copy its
          template's `[Flags]` when saved, a bit each: 8 radar,
          9 tributable, 10 blocking, 11 invulnerable, 12 flying,
          13 flatten_terrain, 14 targetable, 15 random_orientation,
          16 tile_locked, 17 axis_locked, 18 ethereal, 19 corpse_blocking,
          20 revealed, 21 water_based, 22 invisible, 23 ownable,
          24 conform_to_terrain, 25 allow_alpha_blend. Bits 26-31 are the
          game's running state. Only the low byte is read back; the rest
          comes from the template.
  placement:
    doc: What follows the head in a thing record.
    seq:
      - id: version
        type: u4
        valid: 5
      - id: scale
        type: f4
        doc: Size relative to the template's.
      - id: variation
        type: s4
        doc: Which of the template's model variations it shows; -1 for none.
      - id: actor
        type: u4
        doc: |
          The thing id of the actor it belongs to, which moves it and takes
          it away with itself; 0 for none, as in every shipped map.
      - id: seen_by
        type: u2
        doc: |
          The kingdoms that have explored it, bit i for the kingdom whose
          `major_index` is i; only some map types keep it.
      - id: num_remembered
        type: u4
        doc: |
          One slot per major kingdom, by `major_index`, each with what that
          kingdom remembers of it under the fog; none in a shipped map.
      - id: remembered
        type: remembered_slot
        repeat: expr
        repeat-expr: num_remembered
  remembered_slot:
    seq:
      - id: present
        type: flag
      - id: view
        type: remembered_view
        if: present.value == 1
  remembered_view:
    doc: The picture of a thing a kingdom keeps once it has lost sight of it.
    seq:
      - id: version
        type: u4
        valid: 4
      - id: time
        type: f4
        doc: The game time it was taken.
      - id: name
        type: string
        doc: The thing's shown name, e.g. "Tree (Pine)".
      - id: position
        type: f4
        repeat: expr
        repeat-expr: 2
      - id: template
        type: string
      - id: owner
        type: u4
        doc: The thing id of the kingdom that owned it.
      - id: look
        type: s4
        doc: Which of its looks it showed; set back to -1 on loading.
      - id: health
        type: f4
        doc: Held to `max_health` on loading.
      - id: max_health
        type: f4
      - id: running
        type: u1
        doc: A copy of one bit of the thing's running state, bit 30 of `flags`.
      - id: progress
        type: f4
        doc: Thought to be how far a building was built.
      - id: flags
        type: u4
        doc: The thing's `flags` word.
  thing:
    doc: A record in a thing list, sized by its index.
    seq:
      - id: head
        type: thing_head(-1)
      - id: placement
        type: placement
      - id: detail
        size-eos: true
        type:
          switch-on: head.class_id
          cases:
            thing_class::scenery: no_detail
            thing_class::actor: actor
            thing_class::area: area
            thing_class::camera: camera
            thing_class::reactive_scenery: reactive_scenery
            _: undecoded
        doc: Other classes' details are undecoded.
  no_detail:
    doc: The detail of a class that adds nothing to the placement.
    seq: []
  actor_thing:
    doc: |
      A thing record whose detail is an actor, inside another record with
      no size of its own: a kingdom, or an organization's member.
    params:
      - id: class_wanted
        type: s4
    seq:
      - id: head
        type: thing_head(class_wanted)
      - id: placement
        type: placement
      - id: actor
        type: actor
  area:
    doc: A region scripts and triggers test units against.
    seq:
      - id: version
        type: u4
      - id: id
        type: u4
        if: has_id
      - id: id_version
        type: u4
        valid: 2
        if: has_id
      - id: name
        type: string
        doc: The name the map's objectives and triggers use.
      - id: shape
        type: u4
        doc: 1 for a circle, 3 for a box.
      - id: radius
        type: f4
      - id: bounds
        type: f4
        repeat: expr
        repeat-expr: 4
        doc: The box about the position, min x, min y, max x, max y.
      - id: num_inside
        type: u4
      - id: inside
        type: area_occupant
        repeat: expr
        repeat-expr: num_inside
        doc: |
          The things inside it now, which have fired its "entered" events;
          empty in a map saved from the editor.
    instances:
      id_version_if_any:
        pos: 8
        type: u4
      name_len_with_id:
        pos: 12
        type: u2
      num_inside_with_id:
        pos: 38 + name_len_with_id * 2
        type: u4
        if: _io.size >= 42 + name_len_with_id * 2
      has_id:
        value: |
          id_version_if_any == 2
          and _io.size >= 42 + name_len_with_id * 2
          and num_inside_with_id * 5 == _io.size - 42 - name_len_with_id * 2
        doc: |
          Some maps, such as the cutscenes, leave out the id. Its layout is
          tested for directly, as an id's low half can pass for the name's
          length where the id is left out.
  area_occupant:
    seq:
      - id: thing
        type: u4
      - id: scratch
        type: u1
        doc: Used while checking who's inside; 0 when saved.
  camera:
    doc: |
      A camera position for cutscenes and scripted views. It looks at its
      thing's `position`, from the way its `facing` points: x and y the
      direction across the ground, z the rise for each unit of that, so the
      tangent of its angle above the horizontal. The game's own view is
      facing (0.707, -0.707, 0.839), at zoom 1.
    seq:
      - id: version
        type: u4
        doc: 1 or 2.
      - id: name
        type: string
        doc: A plain name from version 2; a string id at version 1.
      - id: name_text
        type: string
        if: version == 1 and _root.is_saved_game and name.len != 0
        doc: In a saved game, the text a version 1 `name` stood for, which the game drops.
      - id: zoom
        type: f4
        doc: |
          How far it looks from, as a multiple of the game's own view's
          distance; the editor's camera properties show it.
  reactive_scenery:
    doc: |
      Trees, grass, hedges and the like, with up to two parts that react to
      units and blasts, as their templates' `DynamicDoodad` components set
      up.
    seq:
      - id: version
        type: u4
        valid: 0
      - id: parts
        type: u4
        doc: The parts the record holds state for, a bit each; 0 stirs, 1 topples.
      - id: template_parts
        type: u4
        doc: |
          The parts its template had when saved; the game adds any the
          template has gained since, in their starting state.
      - id: stir
        type: scenery_part
        if: (parts & 1) != 0
        doc: Set off by units passing through, such as tall grass.
      - id: topple
        type: topple
        if: (parts & 2) != 0
  scenery_part:
    doc: What each part of reactive scenery holds.
    seq:
      - id: version
        type: u4
        valid: 0
      - id: updatable
        type: updatable
      - id: base_version
        type: u4
        valid: 0
  topple:
    doc: The part that falls when hit hard enough, and may grow back.
    seq:
      - id: version
        type: u4
        valid:
          max: 1
      - id: part
        type: scenery_part
      - id: state
        type: u4
        enum: topple_state
      - id: state_time
        type: f4
        doc: The game time the state began.
      - id: regrow_time
        type: f4
        doc: The game time it began growing back.
      - id: direction
        type: f4
        repeat: expr
        repeat-expr: 2
        doc: The way it falls, a unit vector in its own frame.
      - id: growth
        type: f4
        if: version >= 1
        doc: How far grown it was when it fell, 0 to 1.

  # Actors: things made of components, such as units, buildings and herds.
  actor:
    doc: |
      The components' state follows the header with no lengths, in record
      order: Construction first, Mind last, the others by bit. Where a
      component's layout is undecoded, the state is kept as bytes; that
      only works where the record's size is known.
    seq:
      - id: version
        type: u4
        valid:
          min: 9
          max: 14
        doc: Earlier versions are undecoded.
      - id: kingdom
        type: u4
        doc: The owning kingdom's thing id; 0 for none.
      - id: states
        type: u8
        doc: |
          The states it's in, a bit each (see `actor_state`, named by the
          ids of the game's actor state data).
      - id: template_components
        type: u4
        doc: The components its template gives it, a bit each (see `component`).
      - id: components
        type: u4
        doc: |
          The components the record holds state for: the template's, plus
          any the game adds, such as a mind.
      - id: slots
        type: component_slot(_index)
        repeat: expr
        repeat-expr: 31
        if: is_decoded
        doc: One per component bit, in record order.
      - id: trailer
        type: actor_trailer(version)
        if: is_decoded
      - id: state
        size-eos: true
        if: not is_decoded
        doc: The undecoded state and trailer.
    instances:
      is_decoded:
        value: |
          (components & 0x0c005000) == 0 and ((components & 0x10) == 0
            or (template_components & 0x800180) != 0)
        doc: |
          Whether every component's layout is decoded: not a Wall,
          Settlement, Flare or MetaGame, nor the mind of a template that's
          neither an organization, an aircraft nor an element.
  component_slot:
    params:
      - id: slot
        type: u4
    seq:
      - id: state
        type: component(bit, _parent.template_components)
        if: ((_parent.components >> bit) & 1) != 0
    instances:
      bit:
        value: '(slot == 0 ? 15 : (slot == 30 ? 4 : (slot < 5 ? slot - 1 : (slot < 15 ? slot : slot + 1))))'
  component:
    params:
      - id: bit
        type: u4
      - id: template_components
        type: u4
    seq:
      - id: state
        type:
          switch-on: bit
          cases:
            0: body
            1: projectile
            2: character
            3: mover
            4: mind(template_components)
            5: performer
            6: properties
            7: organization
            8: element
            9: plain_component
            10: denizen
            11: supply
            13: structure
            15: construction
            16: recruit
            17: experience
            18: plain_component
            19: mobile_deployment
            20: defender
            21: research
            22: plain_component
            23: aircraft
            24: transport
            25: lair
            28: plain_component
            29: city
            30: hq
        doc: |
          By bit: 0 Body, 1 Projectile, 2 Character, 3 Mover, 4 Mind,
          5 Performer, 6 Properties, 7 Organization, 8 Element, 9 Economy,
          10 Denizen, 11 Supply, 12 Wall, 13 Structure, 14 Settlement,
          15 Construction, 16 Recruit, 17 Experience, 18 Builder,
          19 MobileDeployment, 20 Defender, 21 Research, 22 Detection,
          23 Aircraft, 24 Transport, 25 Lair, 26 Flare, 27 MetaGame,
          28 Portal, 29 City, 30 HQ; as the templates' `[...Component]`
          sections name them.
  actor_trailer:
    doc: What follows an actor's components.
    params:
      - id: version
        type: u4
    seq:
      - id: main_component
        type: s4
        doc: The bit of the component in charge; -1 for none.
      - id: required_object
        type: u4
        if: version >= 2
        doc: The thing id of the object it needs alongside it; 0 for none.
      - id: old_stance
        type: u4
        if: version >= 3 and version < 12
        doc: Ignored; the game works the stance out again.
      - id: has_saved_group
        type: flag
        if: version >= 4
      - id: saved_group
        type: string
        if: version >= 4 and has_saved_group.value == 1
        doc: The name of its kingdom's saved group it's in.
      - id: has_group
        type: flag
        if: version >= 5
      - id: group
        type: u4
        if: version >= 5 and has_group.value == 1
        doc: The thing id of the group thing moving it with others.
      - id: map_string
        type: string
        if: version >= 6
        doc: |
          The MAPSTRINGS key of its own name, such as `name_11542`; empty
          for the template's.
      - id: map_text
        type: string
        if: version >= 6 and _root.is_saved_game and map_string.len != 0
        doc: In a saved game, the text `map_string` stood for (see `is_saved_game`).
      - id: towing
        type: u4
        if: version >= 8
        doc: The thing id of the trailer it tows; 0 for none.
      - id: towed_by
        type: u4
        if: version >= 8
        doc: The thing id of what tows it; 0 for none.
      - id: number
        type: u4
        if: version >= 10
        doc: The ordinal in its name, as in 3rd Infantry Regiment; 0 for none.
      - id: engaged_by
        type: u4s
        if: version >= 11
        doc: The thing ids of the organizations engaging it.
      - id: approached_by
        type: u4s
        if: version >= 11
        doc: The thing ids of the units moving to it.
      - id: attacked_by
        type: u4s
        if: version >= 11
        doc: The thing ids of the actors that have attacked it.
      - id: num_recent_attacks
        type: u4
        if: version >= 11
      - id: recent_attacks
        type: recent_attack
        repeat: expr
        repeat-expr: num_recent_attacks
        if: version >= 11
      - id: num_deploying
        type: u4
        if: version >= 13
        doc: How many units are deploying onto it.
  recent_attack:
    seq:
      - id: attacker
        type: u4
        doc: The attacker's thing id.
      - id: time
        type: f4
        doc: The game time of its latest hit.
      - id: duration
        type: f4
        doc: How long after that it's still counted.
  updatable:
    doc: The component's id among the world's updatable objects.
    seq:
      - id: version
        type: u4
        valid:
          max: 1
      - id: id
        type: s4

  # The decoded components. Times are the world's game time in seconds;
  # thing ids are 0 for none.
  construction:
    doc: A building's construction or upgrade progress.
    seq:
      - id: updatable
        type: updatable
      - id: version
        type: u4
        valid:
          max: 1
      - id: progress
        type: f4s
      - id: upgrade_progress
        type: f4s
        if: version >= 1
      - id: upgrade_template
        type: string
        if: version >= 1
        doc: The template being upgraded to; empty for none.
      - id: old_upgrade
        type: u4
        repeat: expr
        repeat-expr: 2
        if: version == 0
        doc: |
          An upgrade under the old upgrading rules; the game refuses a map
          with either value set.
  body:
    seq:
      - id: version
        type: u4
        valid:
          max: 4
      - id: updatable
        type: updatable
        if: version >= 2
      - id: death_time
        type: f4
        if: version >= 1
        doc: When it died; -1 while alive.
      - id: health
        type: f4
        doc: Its health as a fraction of the template's `health`.
      - id: sink_time
        type: f4
        if: version >= 3
        doc: |
          How long its remains take to sink into the ground, set when it
          dies.
      - id: last_damage_time
        type: f4
        if: version >= 4
        doc: When it last took damage; a large negative number for never.
  mover:
    seq:
      - id: updatable
        type: updatable
      - id: version
        type: u4
        valid:
          max: 8
      - id: destination
        type: vec3
      - id: speed
        type: f4
      - id: target_speed
        type: f4
        doc: The speed it's accelerating or braking towards.
      - id: max_speed
        type: f4
        if: version >= 8
        doc: Its top speed as a fraction of the template's `speed_max`.
      - id: old
        type: vec3
        if: version < 4
        doc: Ignored by the game.
      - id: follow
        type: u4
        doc: The thing id of an actor it's following.
      - id: follow_distance
        type: f4
        doc: How close it keeps to the actor it follows; junk when it follows none.
      - id: old_flag
        type: u1
        if: version >= 1 and version < 7
      - id: turn_instantly
        type: u1
        if: version >= 2
        doc: Whether it snaps to its target facing rather than turning.
      - id: target_facing
        type: vec3
        if: version >= 3
      - id: speed_scale
        type: f4
        if: version >= 3
        doc: A factor on how far it moves for its speed; 1 normally.
      - id: falling
        type: u1
        if: version >= 5
        doc: |
          Whether it's falling or sliding along a set course, as when it
          leaves a transport; also set in the actor's flags.
      - id: fall_drag
        type: f4
        if: version >= 5
        doc: How quickly the fall's speed decays; junk when not falling.
      - id: fall_turns
        type: u1
        if: version >= 6
        doc: Whether it turns to face the way it falls.
      - id: fall_direction
        type: vec3
        if: version >= 6
      - id: has_landing
        type: u1
        if: version >= 6
        doc: Whether the fall ends at `landing`.
      - id: landing
        type: vec3
        if: version >= 6
      - id: landing_offset
        type: vec3
        if: version >= 6
        doc: From where the fall started to `landing`.
  properties:
    seq:
      - id: updatable
        type: updatable
      - id: version
        type: u4
        valid:
          max: 1
      - id: num_properties
        type: u4
      - id: properties
        type: property_slot
        repeat: expr
        repeat-expr: num_properties
  property_slot:
    seq:
      - id: property_class
        type: u4
        valid:
          expr: _ <= 1 or _ == 0xffffffff
        doc: 0, or 1 for the kind with an extra value; 0xFFFFFFFF for none.
      - id: property
        type: property(property_class)
        if: property_class != 0xffffffff
  property:
    doc: |
      A shared property, such as a nation's technology. No shipped map's
      actors have any, so the fields are unverified. The game drops every
      property actors hold in maps of world version 20 or below.
    params:
      - id: property_class
        type: u4
    seq:
      - id: version
        type: u4
        valid:
          max: 3
      - id: gained_at
        type: f4
        doc: The game time the actor gained it.
      - id: source
        type: u4
        if: version >= 1
        doc: |
          Where it came from, e.g. 1 an ability's effect, 2 granted
          kingdom-wide (technology and the like), 5 the terrain the actor
          stands on, 9 its stance.
      - id: id
        type: string
        doc: The shared property data's id.
      - id: duplicate
        type: u1
        if: version >= 2
        doc: |
          Set when the actor already held it from the same source, so this
          copy adds nothing.
      - id: from_actor
        type: u4
        if: version >= 2
        doc: The thing id of the actor it came from; 0 for none.
      - id: extra_version
        type: u4
        valid: 0
        if: property_class == 1 and version >= 3
      - id: extra
        type: u4
        if: property_class == 1 and version >= 3
        doc: A second actor's thing id, set when an ability hands the property over.
  plain_component:
    doc: Economy, Builder, Detection and Portal, which save nothing of their own.
    seq:
      - id: updatable
        type: updatable
      - id: version
        type: u4
        valid: 0
  character:
    seq:
      - id: updatable
        type: updatable
      - id: version
        type: u4
        valid:
          max: 2
      - id: mode
        type: u4
        doc: What its animation is doing, 0 to 5.
      - id: old
        type: u4
        if: version < 1
      - id: animation
        size: 8
        doc: The animation's type and index.
      - id: animation_version
        type: u4
        valid: 0
      - id: animation_state
        size: 13
      - id: pending_stance
        type: s4
        if: version >= 2
        doc: |
          A stance waiting for the next animation to take effect, when the
          new stance needs other animations: a stance's index, -1 the
          template's default, -2 none, as in every map.
  performer:
    doc: Uses the actor's abilities, aiming its turrets.
    seq:
      - id: updatable
        type: updatable
      - id: version
        type: u4
        valid:
          min: 4
          max: 9
        doc: Earlier versions are undecoded.
      - id: stage
        type: u4
        doc: The stage of the ability under way, 0 to 5; 3 when idle.
      - id: mana
        type: f4
        doc: A fraction of the template's `mana_max`.
      - id: target
        type: u4
        doc: The thing id of the ability's target.
      - id: target_position
        type: vec2
        doc: Where the ability is aimed, when not at an actor.
      - id: current_ability
        type: s4
        doc: The index of the ability under way; -1 for none.
      - id: old_abilities
        type: u4s
        if: version < 5
      - id: stage_start
        type: f4
        doc: When the current stage began.
      - id: stage_length
        type: f4
      - id: num_turrets
        type: u4
      - id: turrets
        type: performer_turret(version)
        repeat: expr
        repeat-expr: num_turrets
      - id: current_turret
        type: s4
        doc: The index of the turret the ability uses; -1 for none.
      - id: use_kind
        type: u4
        if: version >= 6
        doc: |
          How the ability under way was started: 1 an ordinary use, 3 a
          bombardment or a commander's own ability; 0 until the actor first
          uses one, as in every map.
      - id: num_abilities
        type: u4
        if: version >= 5
      - id: abilities
        type: ability
        repeat: expr
        repeat-expr: num_abilities
        if: version >= 5
      - id: turrets_turning
        type: u1
        if: version >= 7
        doc: Whether any turret is still turning to its target.
  performer_turret:
    params:
      - id: version
        type: u4
    seq:
      - id: facing
        type: f4
        doc: The angle it points at, in radians.
      - id: last_facing
        type: f4
      - id: aim_time
        type: f4
        if: version >= 7
        doc: When it was last aimed.
      - id: has_target_position
        type: u1
        if: version >= 8
      - id: target_position
        type: vec2
        if: version >= 8
      - id: target
        type: u4
        if: version >= 9
        doc: The thing id it's aimed at; ignored on load.
  damage:
    doc: A hit an element or organization took; its tail depends on the world version.
    seq:
      - id: attacker
        type: u4
        doc: The thing id of the attacker.
      - id: credited
        type: u4
        doc: |
          The thing id of the one credited with the attack when that's
          someone else, such as the commander for its own abilities; 0
          otherwise.
      - id: name
        type: string
        doc: The damage type.
      - id: amount
        type: f4
      - id: time
        type: f4
        doc: The game time it landed.
      - id: old
        type: u1
        if: _root.world_version >= 15 and _root.world_version < 18
        doc: Read and ignored by the game.
      - id: use_kind
        type: u4
        if: _root.world_version >= 18
        doc: How the attack was started, as the performer's `use_kind`.
      - id: cause
        type: u4
        if: _root.world_version >= 20
        doc: What dealt it, e.g. 4 an ability's main damage, 5 its added damage.
  element:
    seq:
      - id: version
        type: u4
        valid:
          max: 3
      - id: updatable
        type: updatable
        if: version >= 1
      - id: old
        type: u1
        if: version <= 1
      - id: num_damages
        type: u4
        if: version >= 3
      - id: damages
        type: damage
        repeat: expr
        repeat-expr: num_damages
        if: version >= 3
        doc: |
          The hits it took in the last few seconds (3 by default), kept only
          while it's the regiment member whose fate the regiment watches;
          empty otherwise.
  organization:
    doc: A herd or regiment, holding its members' whole records.
    seq:
      - id: updatable
        type: updatable
      - id: version
        type: u4
        valid:
          max: 10
      - id: layout_version
        type: u4
        valid: 0
      - id: layout
        type: string
        doc: The `OrganizationLayout` the members are arranged by.
      - id: slots
        type: strings
        doc: Each layout slot's element template; empty for an empty slot.
      - id: num_positions
        type: u4
      - id: positions
        type: organization_position
        repeat: expr
        repeat-expr: num_positions
        doc: The members where they stand.
      - id: old
        type: u4
        repeat: expr
        repeat-expr: num_positions
        if: version >= 2 and version <= 6
      - id: position_templates
        type: string
        repeat: expr
        repeat-expr: num_positions
        if: version >= 7
      - id: leader
        type: s4
        doc: The position of the member in the lead; -1 for none.
      - id: morale
        type: f4
        doc: A fraction of its maximum, the sum of its members'.
      - id: formation
        type: s4
        doc: The index of its formation; -1 for none.
      - id: desired_formation
        type: s4
        if: version >= 3
      - id: old_value
        type: u4
        if: version == 0
      - id: slot_positions
        type: vec2
        repeat: expr
        repeat-expr: num_positions
        doc: Where each position stands relative to the organization.
      - id: replenished
        type: f4
        repeat: expr
        repeat-expr: num_positions
        if: version >= 1
        doc: |
          For each position whose member was lost, the health its
          replacement has built up, the member returning at full health; 0
          for a filled position.
      - id: efficiency
        type: f4
        if: version >= 4
        doc: Its attack efficiency, which eases over time towards `level`.
      - id: formation_aggressive
        type: u1
        if: version >= 4
        doc: Whether its formation is an aggressive one.
      - id: aggressive
        type: u1
        if: version >= 4
        doc: Whether it's aggressive now.
      - id: damage
        type: damage
        if: version >= 4
        doc: The last hit any of its members took.
      - id: level
        type: f4
        if: version >= 5
        doc: The attack efficiency its properties set; 1 in every map.
      - id: time
        type: f4
        if: version >= 6
        doc: A time; 0 in every map.
      - id: position
        type: vec2
        if: version >= 8
        doc: Its position, (x, y), as last recorded.
      - id: hq
        type: u4
        if: version >= 9
        doc: The thing id of the HQ it's attached to.
      - id: transport
        type: u4
        if: version >= 10
        doc: The thing id of the transport carrying it.
  organization_position:
    seq:
      - id: index
        type: s4
        doc: -1 for an empty position.
      - id: member
        type: actor_thing(3)
        if: index >= 0
  denizen:
    doc: Keeps the denizens, such as militia and aircraft, that a building houses.
    seq:
      - id: updatable
        type: updatable
      - id: version
        type: u4
        valid:
          max: 4
      - id: sallied
        type: u1
        if: version >= 1
        doc: Whether its denizens have sallied out.
      - id: escort
        type: u1
        if: version >= 2
        doc: Whether fighter escort is on.
      - id: num_inventory
        type: u4
        if: version >= 3
      - id: inventory
        type: denizen_item
        repeat: expr
        repeat-expr: num_inventory
        if: version >= 3
        doc: One per denizen it holds.
      - id: last_takeoff
        type: f4
        if: version >= 4
        doc: |
          When the last aircraft took off from its runway. It starts at minus
          the runway's `delay`, so the first can go at once.
      - id: waiting
        type: u4s
        if: version >= 3
        doc: Thing ids of the aircraft waiting their turn to take off.
      - id: sorties
        type: u4s
        if: version >= 3
        doc: The ids of its sorties under way, as in DENIZEN_GROUPS.
  denizen_item:
    seq:
      - id: outside
        type: u4
        doc: The denizen's thing id while it's out of the building; 0 while it's inside.
      - id: health
        type: f4
        doc: |
          The health it keeps while inside, where it heals, as a fraction of
          the denizen's maximum.
  supply:
    seq:
      - id: version
        type: u4
        valid:
          max: 2
      - id: updatable
        type: updatable
        if: version >= 1
      - id: stockpile
        type: f4
        if: version >= 2
        doc: A relay's stockpile, as a fraction of the template's `stockpile_max`.
      - id: organization
        type: u4
        if: version >= 2
        doc: The thing id of the organization, such as a corps, it supplies through.
  structure:
    seq:
      - id: version
        type: u4
        valid:
          max: 13
      - id: updatable
        type: updatable
        if: version >= 6
      - id: old
        type: u4
        doc: Ignored by the game.
      - id: old2
        type: strings
        if: version < 1
      - id: num_queued
        type: u4
        if: version >= 2
      - id: queued
        type: queued_item(version)
        repeat: expr
        repeat-expr: num_queued
        if: version >= 2
        doc: What it's making or researching, the item under way first; none in a shipped map.
      - id: queue_end_time
        type: f4
        if: version >= 2
        doc: When the item being made is done.
      - id: queue_length
        type: f4
        if: version >= 2
        doc: How long the item being made takes.
      - id: paused_time
        type: f4
        if: version >= 11
        doc: When the queue was paused; -1 if it isn't.
      - id: pause_reason
        type: s4
        if: version >= 12
        doc: -1 if the queue isn't paused.
      - id: city
        type: u4
        if: version >= 7
        doc: The thing id of the city it belongs to.
  queued_item:
    params:
      - id: version
        type: u4
        doc: The building's.
    seq:
      - id: id
        type: u4
        if: version >= 13
        doc: |
          Unique among queued items; the headquarters slot it's bound for is
          reserved under it.
      - id: kind
        type: u4
        valid:
          max: 2
        doc: 0 a unit, 1 a technology, 2 a unit to be delivered to a place.
      - id: unit
        type: recruit_entry
        if: kind != 1
      - id: place
        type: f4
        repeat: expr
        repeat-expr: 2
        if: kind == 2
      - id: technology
        type: string
        if: kind == 1
      - id: cost
        type: resource_amounts
        if: version >= 4
        doc: What was paid, given back if it's cancelled.
      - id: upkeep
        type: resource_amounts
        if: version >= 4
        doc: What the unit will cost to keep.
      - id: upkeep_held
        type: resource_amounts
        if: version >= 8
        doc: |
          The part of `upkeep` already held against the kingdom's limits while
          it waits at the head of the queue, added back to its upkeep on
          loading.
      - id: old
        type: u4
        if: version == 9
        doc: Ignored by the game.
  layout:
    seq:
      - id: id
        type: string
      - id: version
        type: u4
        valid: 0
      - id: layout
        type: string
        doc: The layout's id again.
      - id: slots
        type: strings
        doc: The element template in each slot, in order; empty for an empty slot.
  recruit:
    seq:
      - id: updatable
        type: updatable
      - id: version
        type: u4
        valid:
          max: 3
      - id: has_rally_point
        type: u1
        if: version >= 1
      - id: rally_point
        type: vec2
        if: version >= 1 and has_rally_point != 0
        doc: Where new recruits head.
      - id: num_entries
        type: u4
        if: version >= 1 and version <= 2
      - id: entries
        type: recruit_entry
        repeat: expr
        repeat-expr: num_entries
        if: version >= 1 and version <= 2
        doc: Read and ignored by the game, as are the two fields after them.
      - id: old_value
        type: u4
        if: version >= 1 and version <= 2
      - id: old_flag
        type: u1
        if: version == 2
  recruit_entry:
    seq:
      - id: template
        type: string
      - id: has_layout
        type: u1
      - id: layout
        type: layout
        if: has_layout != 0
  experience:
    seq:
      - id: version
        type: u4
        valid: 0
      - id: experience
        type: f4
        doc: The points its levels' `experience_required` count against.
  mobile_deployment:
    doc: Lets the actor pack into, or unpack from, another actor.
    seq:
      - id: updatable
        type: updatable
      - id: version
        type: u4
        valid:
          max: 3
      - id: health_fraction
        type: f4
        doc: |
          The share of full health carried across packing: a packed building's
          health over its maximum, given back to the building it unpacks into;
          1 for one that never was a building.
      - id: finish_time
        type: f4
        if: version >= 1
        doc: When packing or unpacking finishes; -1 when not under way.
      - id: old
        type: id_list
        if: version == 2
  resource_amounts:
    doc: An amount of each resource kind.
    seq:
      - id: version
        type: u4
        valid: 0
      - id: amounts
        type: f4s
  id_list:
    seq:
      - id: version
        type: u4
        valid: 0
      - id: ids
        type: u4s
  defender:
    seq:
      - id: updatable
        type: updatable
        doc: Its id is -1 while the building is idle, not yet woken.
      - id: version
        type: u4
        valid:
          max: 2
      - id: num_abilities
        type: u4
        if: version >= 1
      - id: abilities
        type: ability
        repeat: expr
        repeat-expr: num_abilities
        if: version >= 1
      - id: num_engagements
        type: u4
        if: version >= 2
      - id: engagements
        type: defender_engagement
        repeat: expr
        repeat-expr: num_engagements
        if: version >= 2
        doc: One per target its abilities are working on.
  defender_engagement:
    seq:
      - id: target
        type: u4
        doc: The target's thing id.
      - id: organization
        type: u4
        doc: |
          The thing id of the organization registered as engaging it: the
          defender's own regiment, or the defender itself.
  research:
    seq:
      - id: updatable
        type: updatable
      - id: version
        type: u4
        valid: 0
      - id: completed
        type: strings
        doc: The research, as shared property ids, completed at the building.
  transport:
    doc: |
      A unit bringing others onto the map, such as a summoned force. Every
      field is empty or 0 in every map.
    seq:
      - id: version
        type: u4
        valid:
          max: 6
      - id: template
        type: string
        doc: The actor template it delivers.
      - id: has_layout
        type: u1
      - id: layout
        type: layout
        if: has_layout != 0
        doc: The layout of the organization it delivers.
      - id: destination
        type: vec2
        doc: Where to put them.
      - id: started
        type: u1
        doc: Whether it has put down its first unit.
      - id: assigned
        type: u1
        doc: Whether it has been given a delivery; once set, nothing clears it.
      - id: num_to_deliver
        type: u4
        doc: One for each filled place of the layout, or 1 without a layout.
      - id: num_delivered
        type: u4
      - id: old
        type: u4s
        if: version == 0
      - id: last_delivered
        type: u4
        if: version >= 4
        doc: The thing id of the regiment it's delivering; 0 for a single thing.
      - id: next_slot
        type: u4
        doc: |
          The place in the layout, not the slot, to look from for the next to
          deliver.
      - id: cargo_cost
        type: resource_amounts
        doc: |
          What the cargo cost, which the transport counts as costing while it
          carries it; emptied once it's unloaded.
      - id: cargo_upkeep
        type: resource_amounts
        doc: The cargo's upkeep, which the transport charges while it carries it.
      - id: has_summon
        type: u1
        if: version >= 3
      - id: summon
        type: vec2
        if: version >= 3 and has_summon != 0
        doc: |
          The point on the map's edge it came in from, (x, y), which it flies
          back to and leaves by once it's delivered.
      - id: delivered_name
        type: string
        if: version >= 5
        doc: The name triggers know the delivered actor by; empty for none.
      - id: hq
        type: u4
        if: version >= 6
        doc: The thing id of the HQ the delivered organization attaches to; 0 for none.
  lair:
    seq:
      - id: updatable
        type: updatable
      - id: version
        type: u4
        valid: 0
      - id: children
        type: u4s
        doc: Thing ids of the lairs it has spawned.
      - id: unguarded
        type: u4
        doc: |
          0 for a lair that guards itself and the lairs it spawned, sending
          its denizens after whatever damages them; non-zero turns that off.
          Nothing in the game sets it.
      - id: unused
        type: f4
        doc: -1 when the component is made, and never read.
  city:
    seq:
      - id: updatable
        type: updatable
      - id: version
        type: u4
        valid:
          max: 1
      - id: buildings
        type: u4s
        if: version >= 1
        doc: Thing ids of the buildings that make up the city.
  hq:
    seq:
      - id: updatable
        type: updatable
      - id: version
        type: u4
        valid:
          max: 3
      - id: badge
        type: s4
        doc: |
          Index into the HQ's nation's `[Badge]` list, worn on the banners of
          the HQ and the organizations attached to it; -1 for none.
      - id: old
        type: u4s
        if: version == 1
        doc: Read and ignored by the game.
      - id: num_attachments
        type: u4
        if: version >= 2
        doc: |
          Version 0 records end before this in every map, though the game's
          loader reads on as for version 2.
      - id: attachments
        type: hq_attachment(version)
        repeat: expr
        repeat-expr: num_attachments
        if: version >= 2
        doc: Its slots for attached organizations.
  hq_attachment:
    params:
      - id: version
        type: u4
    seq:
      - id: present
        type: u1
      - id: old
        size: 5
        if: present != 0 and version < 3
      - id: kind
        type: u4
        if: present != 0 and version >= 3
        doc: |
          What's attached: 0 an organization, 1 a transport, 3 nothing (dropped
          as the HQ loads). The format also has 2, a place held for an
          organization still being recruited, which AA never uses.
      - id: organization
        type: u4
        if: present != 0 and version >= 3
        doc: The attached thing's id.
      - id: queue_entry
        type: s4
        if: present != 0 and version >= 3
        doc: |
          For kind 2, its entry in the recruit queue; always -1 in AA, which
          never reads it.

  # Minds: an organization's or an element's, as the template's components
  # decide. Aircraft minds are undecoded. A mind is a set of states, such as
  # `cai_move` or `uai_guard`, each with an activity, 0 to 3 (2 for the
  # state it's in), and fields of its own; the fields below are prefixed
  # with their state's name.
  projectile:
    doc: A shell, bomb or grenade in flight.
    seq:
      - id: updatable
        type: updatable
      - id: version
        type: u4
        valid:
          min: 1
          max: 4
      - id: shooter
        type: u4
      - id: target
        type: u4
        doc: 0 for a spot on the ground.
      - id: start
        type: f4
        repeat: expr
        repeat-expr: 3
        doc: Where it left the weapon.
      - id: end
        type: f4
        repeat: expr
        repeat-expr: 3
        doc: Where it will come down.
      - id: ability
        type: string
        doc: What fired it, whose effects it applies on arrival.
      - id: damage
        type: f4
        if: version >= 2
        doc: Fixed when it's fired.
      - id: time_left
        type: f4
      - id: flight_time
        type: f4
        doc: The whole flight's seconds.
      - id: fired_at
        type: f4
      - id: old
        type: u1
        if: version == 3
        doc: Ignored by the game.
      - id: reason
        type: u4
        if: version >= 4
        doc: |
          Why it was fired, which decides what its hit counts as: 1 an
          attack, 2 a reaction, 3 a bombardment, 5 a trigger.
  aircraft:
    doc: A plane.
    seq:
      - id: version
        type: u4
        valid:
          max: 3
      - id: low
        type: flag
        if: version >= 1
        doc: Whether it's flying low, taking off, landing or dropping.
      - id: speed
        type: f4
        if: version >= 1
        doc: As a share of the template's top speed.
      - id: height
        type: f4
        if: version >= 1
        doc: As a share of the template's `operational_height`.
      - id: unknown
        type: f4
        repeat: expr
        repeat-expr: 3
        if: version >= 1
        doc: Never set.
      - id: path
        type: flight_path
        if: version >= 1
      - id: circling
        type: flag
        if: version >= 1
      - id: old
        type: u4
        if: version == 1
        doc: Ignored by the game.
      - id: sortie
        type: u4
        if: version >= 1
        doc: Its own sortie's id, as in DENIZEN_GROUPS; always 0.
      - id: flies_with
        type: u4
        if: version >= 1
        doc: The sortie it flies with; always 0.
      - id: escorting
        type: u4
        if: version >= 1
        doc: The sortie it escorts; always 0.
      - id: old2
        type: u1
        repeat: expr
        repeat-expr: 2
        if: version >= 1 and version < 3
        doc: Ignored by the game.
      - id: updatable
        type: updatable
  flight_path:
    seq:
      - id: version
        type: u4
        valid:
          max: 1
      - id: num_pieces
        type: u4
        if: version >= 1
      - id: pieces
        type: flight_piece
        repeat: expr
        repeat-expr: num_pieces
        if: version >= 1
      - id: along
        type: f4
        if: version >= 1
        doc: How far along the current piece it is, 0 to 1.
      - id: height
        type: f4
        if: version >= 1
        doc: The height it flies the path at.
      - id: target_speed
        type: f4
        if: version >= 1
      - id: length
        type: f4
        if: version >= 1
        doc: The whole path's.
      - id: speed
        type: f4
        if: version >= 1
        doc: Its speed along the path.
  flight_piece:
    doc: A cubic curve.
    seq:
      - id: version
        type: u4
        valid:
          max: 2
      - id: points
        type: f4
        repeat: expr
        repeat-expr: 12
        if: version >= 1
        doc: Start, two control points and end, each x, y and z.
      - id: length
        type: f4
        if: version >= 1
      - id: ground_length
        type: f4
        if: version >= 2
        doc: Its length over the ground, worked out again when missing.
      - id: end_direction
        type: f4
        repeat: expr
        repeat-expr: 3
        if: version >= 1
      - id: end_speed
        type: f4
        if: version >= 1
      - id: start_speed
        type: f4
        if: version >= 1
  aircraft_mind:
    doc: |
      The mind of a template that flies and isn't an organization: its
      sortie, then the state of each of its flight activities, kept whether
      current or not. Its base's `target` is its home.
    seq:
      - id: version
        type: u4
        valid:
          max: 3
      - id: base
        type: mind_base
      - id: sortie
        type: u4
        if: version >= 1
      - id: move
        type: flight_activity(0)
        if: version >= 1
      - id: guard
        type: flight_activity(1)
        if: version >= 1
      - id: recon
        type: flight_activity(2)
        if: version >= 1
      - id: escort
        type: flight_activity(3)
        if: version >= 1
      - id: attack
        type: flight_activity(4)
        if: version >= 1
      - id: join
        type: flight_activity(5)
        if: version >= 1
        doc: Joining its sortie or flying home.
      - id: take_off
        type: flight_activity(6)
        if: version >= 1
      - id: landing
        type: flight_activity(7)
        if: version >= 1
      - id: waiting
        type: flight_activity(8)
        if: version >= 1
        doc: Waiting its turn to take off.
      - id: delivery
        type: flight_activity(9)
        if: version >= 3
  flight_activity:
    params:
      - id: kind
        type: u4
    seq:
      - id: base_version
        type: u4
        valid: 0
      - id: activity
        type: u4
        doc: 0 not in use, 1 just started, 2 running.
      - id: version
        type: u4
        valid:
          max: 4
      - id: state
        type:
          switch-on: kind
          cases:
            0: move_activity(version)
            1: plain_activity(8)
            2: plain_activity(9)
            3: plain_activity(8)
            4: attack_activity(version)
            5: join_activity(version)
            6: plain_activity(5)
            7: plain_activity(4)
            8: plain_activity(0)
            9: plain_activity(45)
        doc: |
          Guard holds the airfield it defends and the intruder it's fighting
          (thing ids); recon whether it has arrived (u1) and the spot it's
          scouting (vec2); escort the escorted sortie's id and the enemy it's
          fighting (thing id); take-off whether it has flown all its legs
          (u1) and its home (thing id); landing its home; delivery whether
          it has started dropping (u1), a vec2 that's overwritten, where the
          load is going (vec2), how far short of it the drop starts (f4), and
          where its run starts, its direction and where it lets the next
          unit go (vec2 each).
  plain_activity:
    params:
      - id: len_data
        type: u4
    seq:
      - id: data
        size: len_data
  move_activity:
    params:
      - id: version
        type: u4
    seq:
      - id: start
        type: flag
        doc: Whether it has a leg to start.
      - id: thing
        type: u4
        doc: The thing it's flying to; 0 for a place.
      - id: point
        type: f4
        repeat: expr
        repeat-expr: 3
        doc: Where it's flying to.
      - id: way
        type: f4
        repeat: expr
        repeat-expr: 3
        doc: The way it's to arrive pointed.
      - id: asks_way
        type: flag
      - id: speed
        type: f4
        doc: As a share of top speed.
      - id: with_sortie
        type: flag
        doc: Whether it flies with its sortie; always 0.
      - id: old
        size: 5
        if: version == 1
        doc: Ignored by the game.
  attack_activity:
    params:
      - id: version
        type: u4
    seq:
      - id: target
        type: u4
      - id: arrived
        type: flag
        if: version >= 1
      - id: range
        type: f4
        if: version >= 1
      - id: unit
        type: u4
        if: version >= 2
        doc: The unit of a regiment it's going for.
      - id: at_thing
        type: flag
        if: version >= 2
        doc: Whether its target is a thing rather than a place.
      - id: aim
        type: f4
        repeat: expr
        repeat-expr: 3
        if: version >= 2
        doc: The point it's aiming at.
      - id: old
        type: u1
        if: version == 2
        doc: Ignored by the game.
      - id: run_part
        type: u4
        if: version >= 3
        doc: |
          The part of its pass it's in: 0 the approach, 1 the run in, 2 and
          3 the climb out, 4 the turn away.
      - id: turn
        type: u4
        if: version >= 4
        doc: Which way the next turn away goes.
  join_activity:
    params:
      - id: version
        type: u4
    seq:
      - id: home
        type: u4
        doc: The home it's heading for.
      - id: approach
        type: f4
        repeat: expr
        repeat-expr: 6
        if: version >= 1
        doc: |
          Where that home stood when the approach point was last worked
          out, then the approach point.
      - id: near
        type: flag
        if: version >= 1
        doc: Whether it's near enough to re-aim at any move.
  mind:
    params:
      - id: template_components
        type: u4
    seq:
      - id: state
        type:
          switch-on: |
            (template_components & 0x80) != 0 ? 0
              : ((template_components & 0x800000) != 0 ? 1 : 2)
          cases:
            0: organization_mind
            1: aircraft_mind
            2: element_mind
  mind_base:
    doc: What every mind's state starts with.
    seq:
      - id: updatable
        type: updatable
      - id: version
        type: u4
        valid:
          max: 3
      - id: denizen_jobs
        type: u4
        doc: |
          Flags for what a building's denizens are sent out to do, such as
          defending the building, sallying or flying a mission; 0 for actors
          that aren't denizens.
      - id: target
        type: u4
        doc: The thing id of the enemy it's set on.
      - id: num_commands
        type: u4
      - id: commands
        type: command
        repeat: expr
        repeat-expr: num_commands
        doc: Orders queued after the current one.
      - id: attack_target
        type: u4
        if: version >= 1
        doc: The thing id of the actor an organization was ordered to attack; 0 for none.
      - id: states
        type: strings
        if: version >= 1
        doc: The names of the states it's in.
      - id: has_command
        type: u1
        if: version >= 3
      - id: command
        type: command
        if: version >= 3 and has_command != 0
        doc: The order it's carrying out.
  command:
    doc: An order for an actor.
    seq:
      - id: version
        type: u4
        valid:
          max: 3
      - id: name
        type: string
        doc: What to do, e.g. `stop`, `move`.
      - id: flags
        type: u4
        doc: |
          Which of the values below count: 0x1 the target, 0x4 the position,
          0x8 the facing, 0x10 the speed, 0x20 the layout, 0x40 extra order
          data, 0x80 the formation, 0x100 the property, 0x200 the option.
      - id: target
        type: u4
        doc: The thing id of the actor it's aimed at.
      - id: template
        type: string
        doc: An actor template's id, such as one to build.
      - id: position
        type: vec2
        doc: Counts with flag 0x4.
      - id: facing
        type: vec2
        doc: The way to face on arrival, counting with flag 0x8.
      - id: speed
        type: f4
        doc: |
          The speed to go at, counting with flag 0x10; 0 for full speed, and
          never more than the actor's top speed.
      - id: queued
        type: u1
        doc: Whether it goes on the end of the queue instead of replacing what's under way.
      - id: option
        type: u1
        if: version >= 3
        doc: |
          A yes/no whose meaning depends on the order, counting with flag
          0x200; for `repair`, a raze.
      - id: formation
        type: string
        if: version >= 1
        doc: A formation's id.
      - id: layout
        type: layout
        if: (flags & 0x20) != 0
      - id: property
        type: string
        if: version >= 2
        doc: A shared property's id.
  path:
    seq:
      - id: version
        type: u4
        valid: 0
      - id: num_points
        type: u4
      - id: points
        type: path_point
        repeat: expr
        repeat-expr: num_points
        doc: The route's end first, the point it's heading for last.
      - id: current
        type: s4
        doc: |
          The stretch of map a route planned in stages was planned to reach;
          -1 for a route that goes all the way.
  path_point:
    seq:
      - id: at
        type: vec2
      - id: heading
        type: vec2
        doc: The unit direction of travel along the leg that ends here.
      - id: kind
        type: u4
        doc: |
          1 a point of the planned route, 2 a finer point of a short stretch
          planned close up, 0 one the unit put in itself to get back onto its
          route or round something in the way.
      - id: failures
        type: u4
        doc: How many times the unit has failed to reach it.
      - id: unused
        type: u4
      - id: source
        type: vec2
        doc: |
          The point it was made from: itself on a route planned for its own
          mover, the regiment's matching point on a member's copy. AA never
          reads it.
  element_mind:
    seq:
      - id: version
        type: u4
        valid:
          max: 14
      - id: base
        type: mind_base
        if: version >= 1
      - id: rest
        type: element_mind_rest(version)
        if: version >= 2
  element_mind_rest:
    doc: Facings are (x, y) directions, (0, -1) for none.
    params:
      - id: version
        type: u4
    seq:
      - id: aggressiveness
        type: u4
        doc: |
          The unit's own, used only outside a regiment: 2 aggressive, 0 not;
          units start at 1.
      - id: sleep_activity
        type: u4
      - id: sleep_next_pack_check
        type: f4
        if: version >= 9
        doc: |
          When an idle unit next checks whether to follow its regiment's leader
          in packing or unpacking, every 3 seconds.
      - id: move_activity
        type: u4
      - id: move_target
        type: u4
        doc: The thing id of the actor it's moving to.
      - id: move_destination
        type: vec2
      - id: move_facing
        type: vec2
        doc: The way to face on arrival.
      - id: move_speed
        type: f4
      - id: move_plans
        type: u4
        doc: |
          How many times it has planned its path for this move; it gives up on
          the third failure.
      - id: move_state
        type: u4
      - id: move_precision
        type: u4
        doc: How close it must get.
      - id: move_planned_destination
        type: vec2
        doc: The destination, (x, y), when the path was last planned.
      - id: move_turn_lead
        type: f4
        doc: |
          How far before each corner of its path it starts to turn; 0 for units
          that turn on the spot.
      - id: move_last_sidestep
        type: f4
        if: version >= 12
        doc: When it last worked a way around something close by.
      - id: move_path
        type: path
      - id: move_blocked
        size: 24
        if: version >= 10
        doc: |
          The last thing that blocked the move: what kind (u4: 0 nothing, 1
          impassable ground, 2 an actor or object, 3 the map's edge), the
          blocker's thing id (u4), the blocked tile's column and row (s4 each) and
          the direction it was moving, (x, y). All zeros, direction (0, -1), for
          none.
      - id: old
        type: u1
        if: version >= 5 and version < 7
      - id: move_kept_up
        type: f4
        if: version >= 7
        doc: |
          When it was last keeping up with its regiment while moving; it goes
          back to the regiment after a while detached.
      - id: kill_activity
        type: u4
      - id: kill_target
        type: u4
      - id: old2
        size: 29
        if: version < 4
      - id: engage_activity
        type: u4
      - id: engage_target
        type: u4
      - id: engage_old
        type: u4
        doc: Ignored by the game.
      - id: engage_unused
        type: u4
        doc: 3 for a new unit; AA never reads or changes it.
      - id: engage_retarget
        type: u1
        doc: Set when it must pick a new target, cleared once it has.
      - id: repair_activity
        type: u4
      - id: repair_approaching
        type: u1
        doc: Set while it's still on its way to what it's to repair.
      - id: repair_target
        type: u4
      - id: repair_raze
        type: u1
        if: version >= 8
        doc: Set for a raze order, which carries on past full health.
      - id: join_activity
        type: u4
      - id: join_target
        type: u4
      - id: reattach_activity
        type: u4
      - id: engage_after
        type: f4
        if: version >= 3
        doc: |
          After falling back to its position, the time before which it won't
          fight again; 0 for none.
      - id: bombard_activity
        type: u4
        if: version >= 4
      - id: old3
        type: u1
        if: version >= 4 and version < 6
      - id: bombard_target
        type: u4
        if: version >= 4
      - id: bombard_location
        type: vec2
        if: version >= 4
      - id: bombard_target_name
        type: string
        if: version >= 4
        doc: |
          The shelled actor's display name, empty when shelling a place; only
          whether it's empty matters.
      - id: unpack_activity
        type: u4
        if: version >= 9
      - id: unpack_location
        type: vec2
        if: version >= 9
      - id: unpack_facing
        type: vec2
        if: version >= 13
      - id: unload_next
        type: f4
        if: version >= 11
        doc: On a transport, when the next passenger gets off.
      - id: deploy_location
        type: vec2
        if: version >= 11
      - id: deploy_blocked
        type: u4
        if: version >= 11
        doc: |
          How many times the spot it was put down at was blocked; it dies the
          sixth time.
      - id: deploy_target
        type: u4
        if: version >= 11
      - id: unload_activity
        type: u4
        if: version >= 14
      - id: deploy_activity
        type: u4
        if: version >= 14
  organization_mind:
    seq:
      - id: version
        type: u4
        valid:
          max: 21
      - id: base
        type: mind_base
        if: version >= 1
      - id: facing
        type: vec2
        if: version >= 1
        doc: A facing, (x, y), to turn to once it stops.
      - id: rest
        type: organization_mind_rest(version)
        if: version >= 2
  organization_mind_rest:
    doc: Facings are (x, y) directions, (0, -1) for none.
    params:
      - id: version
        type: u4
    seq:
      - id: actors
        type: u4s
        doc: Thing ids of actors it keeps a list of.
      - id: sleep_activity
        type: u4
      - id: sleep_placing
        type: u1
        if: version >= 9
        doc: Set while it's sending its members to their formation places.
      - id: sleep_placings
        type: u4
        if: version >= 9
        doc: How many times it has sent them; it tries twice.
      - id: sleep_on_leader
        type: u1
        if: version >= 12
        doc: |
          Set to lay the places out around its leader rather than where it
          stands; AA never sets it.
      - id: rampage_activity
        type: u4
      - id: rampage_gathering
        type: u1
        doc: Set while it's calling in members gone off on their own.
      - id: move_activity
        type: u4
      - id: move_target
        type: u4
        doc: The thing id of the actor it's moving to.
      - id: move_destination
        type: vec2
      - id: move_facing
        type: vec2
        doc: The way to face on arrival.
      - id: move_speed
        type: f4
        doc: The speed it moves at; 0 for full speed.
      - id: move_plans
        type: u4
        doc: How many times it has planned its path for this move.
      - id: move_requested_destination
        type: vec2
        if: version >= 15
        doc: Where it was told to go, before `move_destination` was adjusted.
      - id: move_path
        type: path
      - id: move_formation
        type: s4
        if: version >= 3
        doc: The index of the formation to move in; -1 for none.
      - id: kill_activity
        type: u4
      - id: kill_target
        type: u4
      - id: bombard_activity
        type: u4
      - id: old
        type: u1
        if: version < 8
        doc: Ignored by the game.
      - id: bombard_target
        type: u4
      - id: bombard_target_name
        type: string
        if: version >= 6
        doc: As for a unit's.
      - id: bombard_location
        type: vec2
        if: version >= 6
      - id: siege_activity
        type: u4
        if: version >= 4
      - id: siege_target
        type: u4
        if: version >= 4
        doc: The thing id of the target under siege.
      - id: siege_city
        type: u4
        if: version == 4 or version >= 13
        doc: The thing id of the city the target belongs to.
      - id: chasing_activity
        type: u4
      - id: chasing_target
        type: u4
        doc: The thing id of the organization it's chasing, which got out of reach.
      - id: construct_activity
        type: u4
      - id: construct_approaching
        type: u1
        doc: Set while it's still on its way to the site.
      - id: construct_template
        type: string
        doc: The template of what it's to build.
      - id: construct_location
        type: vec2
      - id: construct_value
        type: s4
        if: version >= 11
        doc: |
          The number the build order carried, its speed as a whole number; -1
          for none. It's handed on to the building.
      - id: construct_facing
        type: vec2
        if: version >= 20
      - id: repair_activity
        type: u4
      - id: repair_approaching
        type: u1
        doc: Set while it's still on its way to the target.
      - id: repair_target
        type: u4
        doc: The thing id of the structure.
      - id: repair_raze
        type: u1
        if: version >= 10
        doc: Set for a raze order.
      - id: guard_activity
        type: u4
      - id: guard_doing
        type: u4
        doc: |
          0 nothing, 1 resting at its post, 2 going back to it, 3 shelling an
          intruder, 4 attacking one.
      - id: guard_sent_back
        type: u1
        doc: Set once it's been sent back to its post.
      - id: guard_target
        type: u4
        doc: |
          The thing id of the actor it guards, whose post moves with it; 0 for a
          place.
      - id: guard_location
        type: vec2
      - id: guard_facing
        type: vec2
      - id: regroup_activity
        type: u4
      - id: reform_activity
        type: u4
      - id: reform_started
        type: f4
        doc: When it began reforming.
      - id: engage_activity
        type: u4
      - id: num_engage_targets
        type: u4
      - id: engage_targets
        size: num_engage_targets * 8
        doc: Two u4s per target.
      - id: engage_siege_city
        type: u4
        if: version >= 18
        doc: |
          The city under siege when the fighting broke out, else 0; AA never
          reads it.
      - id: engage_all_fighting
        type: u1
        if: version >= 19
        doc: Set while every member is fighting a target it may attack.
      - id: engage_old
        type: u1
        if: version >= 5
        doc: Ignored by the game.
      - id: retreat_activity
        type: u4
      - id: retreat_location
        type: vec2
      - id: retreat_started
        type: f4
        doc: When it began retreating; AA never reads it.
      - id: rout_activity
        type: u4
      - id: rout_old
        size: 8
        doc: Ignored by the game.
      - id: rout_started
        type: f4
        doc: When the rout began.
      - id: explore_activity
        type: u4
      - id: explore_around
        type: vec2
        doc: The point, (x, y), it explores around; (0, -1) for none.
      - id: explore_heading
        type: vec2
        doc: The place, (x, y), it's heading for now; (0, -1) for none.
      - id: explore_heading_score
        type: f4
        if: version >= 17
        doc: How good that place was judged; -10000 for none.
      - id: explore_heading_known
        type: u4
        if: version >= 17
        doc: |
          How well its kingdom knows that place: 0 in view, 1 explored, 2 never
          seen.
      - id: explore_kind
        type: u4
        if: version >= 17
        doc: |
          What kind of place it picks: 0 somewhere near it at random, 1 a
          waypoint or the point it was ordered to.
      - id: join_activity
        type: u4
      - id: join_target
        type: u4
        doc: The thing id of the actor it's joining.
      - id: join_arrived
        type: u1
        doc: Set once it has arrived.
      - id: join_portal
        type: u1
        if: version >= 7
        doc: Set when it's joining a portal, which its members go into one by one.
      - id: join_through
        type: u4s
        if: version >= 7
        doc: Thing ids of the members already through the portal.
      - id: exhausted_activity
        type: u4
      - id: unpack_activity
        type: u4
        if: version >= 14
      - id: unpack_location
        type: vec2
        if: version >= 14
      - id: unpack_facing
        type: vec2
        if: version >= 21
      - id: unpack_tries
        type: u4
        if: version >= 16
        doc: |
          How many times it has told its leader to unpack; it gives up on the
          second failure.
      - id: pack_activity
        type: u4
        if: version >= 14
        doc: Ignored on load.
enums:
  relation:
    0: itself
    1: ally
    2: neutral
    3: enemy
  thing_class:
    1:
      id: bare
      doc: A thing with no body, only a place.
    2:
      id: scenery
      doc: |
        A plain object such as a rock, ripple or street light, which only
        ever blocks.
    3: actor
    4: kingdom
    5: team
    6: area
    7: camera
    8:
      id: group
      doc: An invisible actor that leads units moving together.
    9:
      id: reactive_scenery
      doc: |
        Scenery that reacts to what passes it: grass that stirs, trees,
        hedges and fences that topple and may grow back.
  actor_state:
    0: mind_attacking
    1: mind_bombard
    2: mind_building
    3: mind_chasing
    4: mind_engaged
    5: mind_exhausted
    6: mind_guarding
    7: mind_joining
    8: mind_moving
    9: mind_reattaching
    10: mind_regrouping
    11: mind_repairing
    12: mind_resting
    13: mind_retreating
    14: mind_routing
    15: mind_reforming
    16: mind_exploring
    17: mind_rampaging
    18: mind_razing
    19: out_of_supply
    20: under_siege
    21: construction
    22: organization_entrenched
    23: dead
    24: falling
    25: structure_packing
    26: structure_unpacking
    27: structure_normal
    28: structure_researching
    29: structure_upgrading
    30: structure_razing
    31: structure_recruiting
    32: active_construction
    33: summoning
    34: unpacked
    35: mind_packing
    36: mind_unpacking
    37: missing_primary
    38: unloading
    39: disabled
    40: targeted
    41: hq_attached
  topple_state:
    0: standing
    1: trampled
    2: falling
    3: down
    4: bouncing
    5: dead
    6: sinking
    7: regrowing
  rule_type:
    0: bool
    1: int
    2: float
    3: choice
