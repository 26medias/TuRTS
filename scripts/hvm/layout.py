"""The two maps of mods/hvm: the gallery (every model, in rows by faction) and the parade (units on orders)."""

def _num(v):
    return "%.1f" % v

def _place(unit, slot, x, y, order=None):
    s = '(unit: "hvm:%s", owner_slot: %d, pos: (x: %s, y: %s), contents: []' % (unit, slot, _num(x), _num(y))
    if order:
        s += ', start_order: Some((order: "hvm:order_move", target: Point((x: %s, y: %s))))' % (_num(order[0]), _num(order[1]))
    return s + ")"

def _head(map_id, size, overlay=""):
    return """(
    id: "%s",
    size: (x: %s, y: %s),
    environment: Some((background: "#aeb9bf", ground_margin: 60.0, boundary_colour: None, fog: None, antialiasing: Fxaa)),
    ground: Some((base_colour: "hvm:ground_wasteland", normal: None, tile_size: 16.0%s)),
""" % (map_id, _num(size[0]), _num(size[1]), overlay)

def minimal(table, placement):
    """The map that mods/hvm exports until the game lane exports its own: two units, one for each slot (it only has to pack). The gallery is a variant."""
    text = _head("minimal", (40, 40))
    text += "    placements: [\n        " + ",\n        ".join([_place("rifle_infantry", 0, 10, 20), _place("humanoid_robot", 1, 30, 20)]) + ",\n    ],\n"
    text += "    nodes: [],\n    slot_economy: [],\n)\n"
    return text

def gallery(table, placement):
    by = {r[0]: r for r in table}
    out = []
    nodes = []
    def row(ids, slot, y, x0, step):
        x = x0
        for mid in ids:
            out.append(_place(mid, slot, x, y))
            x += step(mid) if callable(step) else step
    # Humans (slot 0): figures and the scanner, vehicles, buildings.
    row(["rifle_infantry", "maser_trooper", "emp_sapper", "surveyor"], 0, 16, 14, 14)
    out.append(_place("survey_scanner", 0, 70, 16))
    row(["engineer_truck", "supply_truck", "battle_tank", "laser_air_defence"], 0, 34, 16, 17)
    row(["field_hq", "barracks", "vehicle_workshop", "farm", "fuel_refinery", "reactor", "salvage_lab", "gun_turret"], 0, 60, 16, 18)
    # Machines (slot 1).
    row(["humanoid_robot", "robot_dog", "scan_drone", "attack_drone", "constructor", "hacker"], 1, 156, 14, 12)
    row(["hauler", "sentient_tank"], 1, 174, 16, 17)
    row(["compute_core", "assembler", "belt_segment", "pylon", "power_plant", "lithium_extractor", "research_node", "beam_turret"], 1, 200, 16, 18)
    # Neutral: two nodes and two creatures. The creatures belong to slot 1 (a unit needs a slot).
    nodes.append('(node: "hvm:metal_ore_node", pos: (x: 20.0, y: 245.0), remaining: 1000)')
    nodes.append('(node: "hvm:deposit_marker", pos: (x: 38.0, y: 245.0), remaining: 1000)')
    out.append(_place("feral_machine", 1, 56, 245))
    out.append(_place("wild_boar", 1, 68, 245))
    # The same unarmed types for both slots, side by side: the owner colour.
    for mid, x0, y, gap in [("surveyor", 170, 16, 6), ("supply_truck", 188, 16, 14), ("farm", 176, 44, 20), ("barracks", 176, 70, 20), ("field_hq", 176, 98, 20)]:
        out.append(_place(mid, 0, x0, y))
        out.append(_place(mid, 1, x0 + gap, y))
    # One overlay patch (the concrete of base_concrete.png) under the buildings of the Humans: the proof that the overlay works.
    patch = ', overlay: Some((colour: "#ffffff", base_colour: Some("hvm:ground_concrete"), tile_size: 16.0, roughness: 1.0, patches: [(centre: (x: 76.0, y: 60.0), size: (x: 150.0, y: 26.0), feather: 6.0)]))'
    text = _head("gallery", (240, 265), patch)
    text += "    placements: [\n        " + ",\n        ".join(out) + ",\n    ],\n"
    text += "    nodes: [\n        " + ",\n        ".join(nodes) + ",\n    ],\n"
    text += "    slot_economy: [],\n)\n"
    return text

def parade(table, placement):
    out = []
    humans = ["rifle_infantry", "maser_trooper", "emp_sapper", "surveyor", "engineer_truck", "supply_truck", "battle_tank", "laser_air_defence"]
    machines = ["humanoid_robot", "robot_dog", "scan_drone", "attack_drone", "constructor", "hauler", "sentient_tank", "hacker"]
    for slot, ids, y0 in [(0, humans, 10), (1, machines, 84)]:
        for i, mid in enumerate(ids):
            y = y0 + 5 * i
            for k in range(3):
                out.append(_place(mid, slot, 12 + 5 * k, y, order=(150, y)))
    # Duels, far from the lanes: the shoot and the fall clips.
    for human, machine, y in [("rifle_infantry", "humanoid_robot", 20), ("maser_trooper", "robot_dog", 45), ("emp_sapper", "hacker", 70), ("surveyor", "attack_drone", 95)]:
        out.append(_place(human, 0, 220, y))
        out.append(_place(machine, 1, 230, y))
    text = _head("parade", (260, 125))
    text += "    placements: [\n        " + ",\n        ".join(out) + ",\n    ],\n"
    text += "    nodes: [],\n    slot_economy: [],\n)\n"
    return text

def proof(table, placement):
    """The map for the proofs of API 0.2.32 (scripts/hvm/variants): areas in rows, each with its own camera start (variant.py: make_variant).

    The match starts when the server starts, before the page is ready, so a walker must be in view at any time: each lane has a unit every
    15 m, from x = 4, and every unit walks east; the camera of a walk shot stands at x = 380. A unit that is in a fight plays its attack clip,
    not its walk clip, so the lanes of the two sides are 48 m apart (no weapon reaches). A duel has a high health (variant.py).
      A  y 20       the armed figures stand still, 4 m apart; humans at x 20..28, machines at x 70..74, so that no weapon reaches (idle)   camera (24, 22) and (72, 22)
      B  y 50..62   lanes of rifle, maser and sapper (humans)                                 camera (380, 56)
         y 110..116 lanes of humanoid robot and robot dog (machines)                          camera (380, 113)
      C  y 140..172 duels: figure against figure (the shoot clip), 16 m apart                 camera (380, 140), (380, 156), (380, 172)
      D  y 210      tanks drive east past a pylon 14 m to the south of the lane                camera (380, 214)
      E  y 262      a gun turret, and humanoid robots that walk past it 8 m to the south       camera (380, 266)
      F  y 300      the two drones, still                                                      camera (380, 302)
      G  y 330..370 a battle tank and a sentient tank walk to each other and fight (a wreck); a barracks, and a sentient tank that walks to it (a wreck)
    """
    out = []
    # A: idle
    for mid, slot, x in [("rifle_infantry", 0, 20), ("maser_trooper", 0, 24), ("emp_sapper", 0, 28), ("humanoid_robot", 1, 70), ("robot_dog", 1, 74)]:
        out.append(_place(mid, slot, x, 20))
    # B: lanes, a unit every 15 m. Humans are slot 0, machines slot 1.
    for y, mid, slot in [(50, "rifle_infantry", 0), (56, "maser_trooper", 0), (62, "emp_sapper", 0), (110, "humanoid_robot", 1), (116, "robot_dog", 1)]:
        for k in range(26):
            out.append(_place(mid, slot, 4 + 15 * k, y, order=(750, y)))
    # C: duels (they stand 7 m apart and shoot each other)
    for y, human, machine in [(140, "rifle_infantry", "humanoid_robot"), (156, "maser_trooper", "robot_dog"), (172, "emp_sapper", "hacker")]:
        out.append(_place(human, 0, 376, y))
        out.append(_place(machine, 1, 384 if machine != "robot_dog" else 380, y))
    # D: tanks drive east past a pylon (slot 1) that stands 14 m to the south of the lane.
    out.append(_place("pylon", 1, 380, 224))
    for k in range(25):
        out.append(_place("battle_tank", 0, 4 + 15 * k, 210, order=(750, 210)))
    # E: a gun turret (slot 0) and humanoid robots (slot 1) that walk east, 8 m to the south of it.
    out.append(_place("gun_turret", 0, 380, 262))
    for k in range(26):
        out.append(_place("humanoid_robot", 1, 4 + 15 * k, 270, order=(750, 270)))
    # F: drones
    out.append(_place("scan_drone", 1, 372, 300))
    out.append(_place("attack_drone", 1, 388, 300))
    # G: a battle tank (slot 0) and a sentient tank (slot 1) walk to each other from 300 m apart; a barracks (slot 0) and a sentient tank
    # that walks 280 m to it.
    out.append(_place("battle_tank", 0, 230, 330, order=(380, 330)))
    out.append(_place("sentient_tank", 1, 530, 330, order=(385, 330)))
    out.append(_place("barracks", 0, 380, 370))
    out.append(_place("sentient_tank", 1, 100, 370, order=(358, 370)))
    text = _head("proof", (760, 400))
    text += "    placements: [\n        " + ",\n        ".join(out) + ",\n    ],\n"
    text += "    nodes: [],\n    slot_economy: [],\n)\n"
    return text
