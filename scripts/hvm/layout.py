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
