"""Bounds of a GLB file for the scale rule: the node transforms are applied; a skinned mesh uses the first key of a clip.

The pack check (crates/turts_mod_runtime/src/models.rs: bounds, pose_bounds) does the same: the bounds of the scene nodes, and for a clip the bounds of its first authored frame including the skin.
"""
import json, struct
import numpy as np

COMP = {5120: ("b", 1), 5121: ("B", 1), 5122: ("h", 2), 5123: ("H", 2), 5125: ("I", 4), 5126: ("f", 4)}
NCOMP = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4, "MAT4": 16}

class Glb:
    def __init__(self, path):
        b = open(path, "rb").read()
        n, = struct.unpack("<I", b[12:16])
        self.js = json.loads(b[20:20 + n])
        off = 20 + n
        self.bin = b""
        while off < len(b):
            ln, kind = struct.unpack("<II", b[off:off + 8])
            if kind == 0x004E4942:
                self.bin = b[off + 8:off + 8 + ln]
            off += 8 + ln

    def accessor(self, i):
        a = self.js["accessors"][i]
        bv = self.js["bufferViews"][a["bufferView"]]
        fmt, size = COMP[a["componentType"]]
        nc = NCOMP[a["type"]]
        stride = bv.get("byteStride", nc * size)
        start = bv.get("byteOffset", 0) + a.get("byteOffset", 0)
        out = np.empty((a["count"], nc), dtype=np.float64)
        for k in range(a["count"]):
            out[k] = struct.unpack_from("<" + fmt * nc, self.bin, start + k * stride)
        if a.get("normalized"):
            out /= {"b": 127.0, "B": 255.0, "h": 32767.0, "H": 65535.0}[fmt]
        return out

    def local(self, n, pose=None):
        node = self.js["nodes"][n]
        t, r, s = node.get("translation", [0, 0, 0]), node.get("rotation", [0, 0, 0, 1]), node.get("scale", [1, 1, 1])
        if pose and n in pose:
            t = pose[n].get("t", t); r = pose[n].get("r", r); s = pose[n].get("s", s)
        if "matrix" in node and not (pose and n in pose):
            return np.array(node["matrix"], dtype=np.float64).reshape(4, 4).T
        x, y, z, w = r
        R = np.array([[1 - 2 * (y * y + z * z), 2 * (x * y - z * w), 2 * (x * z + y * w)],
                      [2 * (x * y + z * w), 1 - 2 * (x * x + z * z), 2 * (y * z - x * w)],
                      [2 * (x * z - y * w), 2 * (y * z + x * w), 1 - 2 * (x * x + y * y)]])
        M = np.eye(4)
        M[:3, :3] = R * np.array(s)
        M[:3, 3] = t
        return M

    def first_frame(self, clip):
        """The pose of the first key of the clip (name), as {node: {t, r, s}}."""
        anim = next(a for a in self.js["animations"] if a.get("name") == clip)
        pose = {}
        for ch in anim["channels"]:
            smp = anim["samplers"][ch["sampler"]]
            vals = self.accessor(smp["output"])
            k = 1 if smp.get("interpolation") == "CUBICSPLINE" else 0
            key = {"translation": "t", "rotation": "r", "scale": "s"}.get(ch["target"]["path"])
            if key:
                pose.setdefault(ch["target"]["node"], {})[key] = list(vals[k])
        return pose

    def bounds(self, clip=None):
        js = self.js
        pose = self.first_frame(clip) if clip else None
        parent = {}
        for i, n in enumerate(js["nodes"]):
            for c in n.get("children", []):
                parent[c] = i
        world = {}
        def w(i):
            if i not in world:
                world[i] = (w(parent[i]) if i in parent else np.eye(4)) @ self.local(i, pose)
            return world[i]
        lo = np.full(3, 1e9)
        hi = np.full(3, -1e9)
        for i, n in enumerate(js["nodes"]):
            if "mesh" not in n:
                continue
            for p in js["meshes"][n["mesh"]]["primitives"]:
                pos = self.accessor(p["attributes"]["POSITION"])
                homog = np.hstack([pos, np.ones((len(pos), 1))])
                if "skin" in n and pose is not None and "JOINTS_0" in p["attributes"]:
                    skin = js["skins"][n["skin"]]
                    ibm = self.accessor(skin["inverseBindMatrices"]).reshape(-1, 4, 4).transpose(0, 2, 1)
                    mats = np.array([w(j) @ ibm[k] for k, j in enumerate(skin["joints"])])
                    jt = self.accessor(p["attributes"]["JOINTS_0"]).astype(int)
                    wt = self.accessor(p["attributes"]["WEIGHTS_0"])
                    out = np.zeros((len(pos), 3))
                    for k in range(4):
                        out += wt[:, k:k + 1] * np.einsum("nij,nj->ni", mats[jt[:, k]], homog)[:, :3]
                    pts = out
                else:
                    pts = (w(i) @ homog.T).T[:, :3]
                lo = np.minimum(lo, pts.min(axis=0))
                hi = np.maximum(hi, pts.max(axis=0))
        return lo.tolist(), hi.tolist()

    def node_names(self):
        return [n.get("name") for n in self.js["nodes"]]


def _slerp(a, b, t):
    a = np.array(a, dtype=np.float64); b = np.array(b, dtype=np.float64)
    d = float(np.dot(a, b))
    if d < 0:
        b = -b; d = -d
    if d > 0.9995:
        r = a + t * (b - a)
    else:
        th = np.arccos(d)
        r = (np.sin((1 - t) * th) * a + np.sin(t * th) * b) / np.sin(th)
    return list(r / np.linalg.norm(r))

def sample_pose(glb, clip, time):
    """The pose of the clip at a time in seconds, as {node: {t, r, s}} (linear keys; step and cubic keys read as linear)."""
    anim = next(a for a in glb.js["animations"] if a.get("name") == clip)
    pose = {}
    for ch in anim["channels"]:
        smp = anim["samplers"][ch["sampler"]]
        key = {"translation": "t", "rotation": "r", "scale": "s"}.get(ch["target"]["path"])
        if not key:
            continue
        times = glb.accessor(smp["input"])[:, 0]
        vals = glb.accessor(smp["output"])
        if smp.get("interpolation") == "CUBICSPLINE":
            vals = vals[1::3]
        i = int(np.searchsorted(times, time, side="right")) - 1
        if i < 0:
            v = vals[0]
        elif i >= len(times) - 1:
            v = vals[-1]
        else:
            f = (time - times[i]) / (times[i + 1] - times[i])
            v = _slerp(vals[i], vals[i + 1], f) if key == "r" else vals[i] + f * (vals[i + 1] - vals[i])
        pose.setdefault(ch["target"]["node"], {})[key] = list(v)
    return pose

def clip_duration(glb, clip):
    anim = next(a for a in glb.js["animations"] if a.get("name") == clip)
    return max(float(glb.accessor(s["input"])[:, 0].max()) for s in anim["samplers"])

def joint_positions(glb, pose):
    """World position of every node (model space) for a pose."""
    js = glb.js
    parent = {}
    for i, n in enumerate(js["nodes"]):
        for c in n.get("children", []):
            parent[c] = i
    world = {}
    def w(i):
        if i not in world:
            world[i] = (w(parent[i]) if i in parent else np.eye(4)) @ glb.local(i, pose)
        return world[i]
    return {i: w(i)[:3, 3] for i in range(len(js["nodes"]))}

def measure_walk(glb, clip, feet, steps=240):
    """The speed of the feet in contact with the ground (the lowest third of their height), in model units per second,
    and the direction that the body looks along: the opposite of the horizontal velocity of a foot in contact.
    Returns (speed_median, forward_xz_unit_vector, per-foot list). Multiply the speed by the clip length and by scale for the stride in metres."""
    dur = clip_duration(glb, clip)
    dt = dur / steps
    track = {f: [] for f in feet}
    for k in range(steps + 1):
        pos = joint_positions(glb, sample_pose(glb, clip, min(k * dt, dur)))
        for f in feet:
            track[f].append(pos[f])
    speeds, vecs, per = [], [], []
    for f in feet:
        p = np.array(track[f])
        h = p[:, 1]
        low = h < h.min() + (h.max() - h.min()) / 3.0
        v = (p[2:] - p[:-2]) / (2 * dt)
        sel = low[1:-1]
        if sel.sum() == 0:
            continue
        vh = v[sel][:, [0, 2]]
        sp = np.linalg.norm(vh, axis=1)
        speeds.extend(sp.tolist())
        vecs.append(vh.mean(axis=0))
        per.append((glb.js["nodes"][f].get("name"), float(np.median(sp)), float(h.min()), float(h.max())))
    fwd = -np.sum(vecs, axis=0)
    fwd = fwd / (np.linalg.norm(fwd) + 1e-12)
    return float(np.median(speeds)), fwd.tolist(), per
