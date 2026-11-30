#!/usr/bin/env -S blender -b -P
"""fishcli isometric sprite baker.

Builds a handful of assets procedurally, renders each through a true
isometric orthographic camera, writes one transparent PNG per asset plus a
packed sheet + JSON atlas.

    blender -b -P tools/blender/build_tiles.py -- --out assets/iso --tile 64

Pixel-art constraints enforced here:
  * no anti-aliasing (1 sample, filter width 0) so edges land on exact pixels
  * flat/emission-ish shading from a tiny fixed palette, no textures
  * orthographic camera with ortho_scale locked to the tile grid, so a tile of
    world-size 1.0 always lands on exactly TILE x TILE/2 pixels and sprites
    tile seamlessly
  * camera at true isometric: 45 deg yaw, atan(1/sqrt(2)) ~ 35.264 deg
    elevation gives the 2:1 diamond that a 2x pixel grid wants, so we use the
    "game isometric" 30 deg variant only if --angle=30 is passed
"""

import json
import math
import os
import sys

import bpy
import bmesh
from mathutils import Vector

# ----------------------------------------------------------------- args ----

argv = sys.argv[sys.argv.index("--") + 1 :] if "--" in sys.argv else []


def arg(name, default):
    key = "--" + name
    for i, a in enumerate(argv):
        if a == key and i + 1 < len(argv):
            return argv[i + 1]
        if a.startswith(key + "="):
            return a.split("=", 1)[1]
    return default


OUT = os.path.abspath(arg("out", "assets/iso"))
TILE_W = int(arg("tile", 64))          # px across one tile diamond
TILE_H = TILE_W // 2                   # 2:1 iso
ANGLE = float(arg("angle", 35.264))    # elevation in degrees
SHEET_COLS = int(arg("sheetcols", 8))

os.makedirs(OUT, exist_ok=True)

# A deliberately tiny palette. Flat colours only - the "shading" is baked by
# giving each face of a prop a different palette entry, which is what gives
# hand-drawn pixel art its look instead of a smooth gradient.
PAL = {
    "grass_top":   (0.36, 0.60, 0.27),
    "grass_side":  (0.24, 0.40, 0.18),
    "grass_dark":  (0.17, 0.29, 0.13),
    "water_top":   (0.20, 0.42, 0.68),
    "water_side":  (0.13, 0.28, 0.47),
    "water_dark":  (0.09, 0.19, 0.34),
    "sand_top":    (0.82, 0.74, 0.50),
    "sand_side":   (0.62, 0.55, 0.36),
    "sand_dark":   (0.45, 0.40, 0.26),
    "rock_top":    (0.52, 0.52, 0.55),
    "rock_side":   (0.36, 0.36, 0.39),
    "rock_dark":   (0.24, 0.24, 0.27),
    "pine_light":  (0.22, 0.45, 0.26),
    "pine_dark":   (0.13, 0.29, 0.17),
    "trunk":       (0.33, 0.22, 0.13),
    "wall":        (0.78, 0.70, 0.55),
    "wall_dark":   (0.55, 0.48, 0.36),
    "roof":        (0.60, 0.28, 0.22),
    "roof_dark":   (0.42, 0.18, 0.14),
    "door":        (0.30, 0.20, 0.14),
    "skin":        (0.90, 0.74, 0.56),
    "coat":        (0.78, 0.30, 0.25),
    "coat_dark":   (0.55, 0.20, 0.17),
    "boots":       (0.25, 0.22, 0.20),
    "hat":         (0.85, 0.72, 0.35),
}

_mats = {}


def mat(name):
    """Flat emission material: no lighting model, so the colour that lands in
    the PNG is exactly the palette entry. Shading comes from geometry choices."""
    if name in _mats:
        return _mats[name]
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    nt = m.node_tree
    nt.nodes.clear()
    out = nt.nodes.new("ShaderNodeOutputMaterial")
    em = nt.nodes.new("ShaderNodeEmission")
    em.inputs["Color"].default_value = (*PAL[name], 1.0)
    em.inputs["Strength"].default_value = 1.0
    nt.links.new(em.outputs["Emission"], out.inputs["Surface"])
    _mats[name] = m
    return m


# --------------------------------------------------------------- scene -----


def reset_scene():
    bpy.ops.wm.read_factory_settings(use_empty=True)
    _mats.clear()
    sc = bpy.context.scene
    sc.render.engine = "BLENDER_EEVEE_NEXT" if "BLENDER_EEVEE_NEXT" in [
        e.identifier for e in bpy.types.RenderSettings.bl_rna.properties["engine"].enum_items
    ] else "BLENDER_EEVEE"
    sc.render.film_transparent = True
    sc.render.image_settings.file_format = "PNG"
    sc.render.image_settings.color_mode = "RGBA"
    sc.render.image_settings.compression = 90
    # --- the pixel-art switches
    sc.render.filter_size = 0.0            # no reconstruction filter -> no AA
    sc.render.use_border = False
    if hasattr(sc.render, "use_antialiasing"):
        sc.render.use_antialiasing = False
    if hasattr(sc, "eevee"):
        try:
            sc.eevee.taa_render_samples = 1
        except Exception:
            pass
    sc.view_settings.view_transform = "Standard"   # no filmic/AgX colour shift
    sc.view_settings.look = "None"
    sc.display_settings.display_device = "sRGB"
    return sc


def add_cam(sc, ortho_tiles, px_w, px_h, elev_deg, target=(0, 0, 0)):
    """Isometric orthographic camera.

    ortho_scale is set so that `ortho_tiles` world units span the image width.
    With yaw=45 the projected width of a 1x1 tile is sqrt(2) world units, so
    callers pass ortho_tiles = sqrt(2) * tiles_across to get an exact fit.
    """
    cam_data = bpy.data.cameras.new("cam")
    cam_data.type = "ORTHO"
    cam_data.ortho_scale = ortho_tiles
    cam = bpy.data.objects.new("cam", cam_data)
    sc.collection.objects.link(cam)

    elev = math.radians(elev_deg)
    yaw = math.radians(45.0)
    dist = 20.0
    cam.location = (
        target[0] + dist * math.cos(elev) * math.sin(yaw),
        target[1] - dist * math.cos(elev) * math.cos(yaw),
        target[2] + dist * math.sin(elev),
    )
    # point at target
    direction = Vector(target) - cam.location
    cam.rotation_euler = direction.to_track_quat("-Z", "Y").to_euler()

    sc.camera = cam
    sc.render.resolution_x = px_w
    sc.render.resolution_y = px_h
    sc.render.resolution_percentage = 100
    sc.render.pixel_aspect_x = 1.0
    sc.render.pixel_aspect_y = 1.0
    return cam


def box(name, size, loc, material, taper=None):
    """Axis-aligned box, optionally tapered toward +Z (for roofs/trees)."""
    me = bpy.data.meshes.new(name)
    ob = bpy.data.objects.new(name, me)
    bpy.context.scene.collection.objects.link(ob)
    bm = bmesh.new()
    bmesh.ops.create_cube(bm, size=1.0)
    bm.to_mesh(me)
    bm.free()
    ob.scale = size
    ob.location = loc
    ob.data.materials.append(mat(material))
    if taper is not None:
        for v in me.vertices:
            if v.co.z > 0:
                v.co.x *= taper
                v.co.y *= taper
    return ob


def cone(name, radius, height, loc, material, verts=8):
    me = bpy.data.meshes.new(name)
    ob = bpy.data.objects.new(name, me)
    bpy.context.scene.collection.objects.link(ob)
    bm = bmesh.new()
    bmesh.ops.create_cone(
        bm, cap_ends=True, cap_tris=False, segments=verts,
        radius1=radius, radius2=0.0, depth=height,
    )
    bm.to_mesh(me)
    bm.free()
    ob.location = loc
    ob.data.materials.append(mat(material))
    return ob


def render_to(path):
    bpy.context.scene.render.filepath = path
    bpy.ops.render.render(write_still=True)


# ---------------------------------------------------------------- assets ---
# Every asset is modelled inside a 1x1 tile footprint centred on the origin,
# with z=0 the top of the ground plane. That shared convention is what makes
# the sprites line up when blitted on the iso grid.

TILE_DEPTH = 0.25   # thickness of the ground slab, gives the visible side walls


def build_ground(top, side, dark, wave=False):
    slab = box("slab", (1.0, 1.0, TILE_DEPTH), (0, 0, -TILE_DEPTH / 2), side)
    # separate top face material so the lit face reads as a different palette
    me = slab.data
    me.materials.append(mat(top))
    me.materials.append(mat(dark))
    for p in me.polygons:
        n = p.normal
        if n.z > 0.5:
            p.material_index = 1          # top
        elif n.x > 0.5:
            p.material_index = 0          # right side
        elif n.y < -0.5:
            p.material_index = 2          # left side (darker)
        else:
            p.material_index = 2
    if wave:
        # chunky, quantised ripples - low poly on purpose so they pixelate well
        bpy.context.view_layer.objects.active = slab
        bpy.ops.object.mode_set(mode="EDIT")
        bm = bmesh.from_edit_mesh(me)
        bmesh.ops.subdivide_edges(bm, edges=bm.edges[:], cuts=5, use_grid_fill=True)
        for v in bm.verts:
            if v.co.z > 0:
                v.co.z += 0.035 * round(math.sin(v.co.x * 9.0) + math.cos(v.co.y * 7.0))
        bmesh.update_edit_mesh(me)
        bpy.ops.object.mode_set(mode="OBJECT")
    return slab


def asset_grass():
    build_ground("grass_side", "grass_top", "grass_dark")


def asset_water():
    build_ground("water_side", "water_top", "water_dark", wave=True)


def asset_sand():
    build_ground("sand_side", "sand_top", "sand_dark")


def asset_rock():
    build_ground("rock_side", "rock_top", "rock_dark")
    box("boulder", (0.42, 0.38, 0.30), (0.08, -0.05, 0.14), "rock_top", taper=0.55)
    box("boulder2", (0.26, 0.24, 0.18), (-0.24, 0.18, 0.08), "rock_side", taper=0.6)


def asset_pine():
    build_ground("grass_side", "grass_top", "grass_dark")
    box("trunk", (0.10, 0.10, 0.34), (0, 0, 0.17), "trunk")
    cone("tier0", 0.46, 0.52, (0, 0, 0.46), "pine_dark")
    cone("tier1", 0.36, 0.46, (0, 0, 0.76), "pine_light")
    cone("tier2", 0.24, 0.38, (0, 0, 1.04), "pine_dark")


def asset_house():
    build_ground("sand_side", "sand_top", "sand_dark")
    box("walls", (0.78, 0.70, 0.50), (0, 0, 0.25), "wall")
    me = bpy.context.scene.objects["walls"].data
    me.materials.append(mat("wall_dark"))
    for p in me.polygons:
        if p.normal.y < -0.5 or p.normal.x < -0.5:
            p.material_index = 1
    box("roof", (0.94, 0.86, 0.34), (0, 0, 0.66), "roof", taper=0.08)
    me = bpy.context.scene.objects["roof"].data
    me.materials.append(mat("roof_dark"))
    for p in me.polygons:
        if p.normal.y < -0.3:
            p.material_index = 1
    box("door", (0.18, 0.02, 0.30), (0.10, -0.36, 0.15), "door")


def asset_player():
    box("boots", (0.16, 0.14, 0.12), (0, 0, 0.06), "boots")
    box("coat", (0.24, 0.20, 0.30), (0, 0, 0.26), "coat")
    me = bpy.context.scene.objects["coat"].data
    me.materials.append(mat("coat_dark"))
    for p in me.polygons:
        if p.normal.y < -0.3 or p.normal.x < -0.3:
            p.material_index = 1
    box("head", (0.17, 0.16, 0.16), (0, 0, 0.49), "skin")
    box("hat", (0.30, 0.28, 0.05), (0, 0, 0.585), "hat")
    box("hatcrown", (0.17, 0.16, 0.08), (0, 0, 0.63), "hat")
    box("rod", (0.02, 0.02, 0.62), (0.16, -0.10, 0.45), "trunk")


# name -> (builder, tiles_tall)
# tiles_tall says how many tile-heights of vertical room the sprite needs; the
# render is TILE_W wide and TILE_H*tiles_tall + slab tall so props can stick up
# out of their footprint without being clipped.
ASSETS = {
    "grass":  (asset_grass, 1),
    "water":  (asset_water, 1),
    "sand":   (asset_sand, 1),
    "rock":   (asset_rock, 2),
    "pine":   (asset_pine, 4),
    "house":  (asset_house, 3),
    "player": (asset_player, 3),
}


def bake():
    atlas = {}
    sqrt2 = math.sqrt(2.0)
    for name, (builder, tall) in ASSETS.items():
        sc = reset_scene()
        builder()
        # width: one tile across the diagonal = sqrt(2) world units
        px_w = TILE_W
        px_h = TILE_H * tall
        ortho_w = sqrt2
        # the camera frames `ortho_w` horizontally; vertical extent follows the
        # aspect ratio automatically, so we offset the target to keep the tile
        # footprint pinned to the bottom of the frame
        world_h = ortho_w * px_h / px_w
        # the tile top surface should sit so the diamond occupies the lowest
        # TILE_H + slab pixels of the image
        z_target = (world_h / 2.0) - (ortho_w / 2.0) * (TILE_H / TILE_W) - TILE_DEPTH
        sc2 = bpy.context.scene
        add_cam(sc2, ortho_w, px_w, px_h, ANGLE, target=(0, 0, z_target))
        path = os.path.join(OUT, f"{name}.png")
        render_to(path)
        atlas[name] = {
            "file": os.path.basename(path),
            "w": px_w,
            "h": px_h,
            "tiles_tall": tall,
            # where the tile's footprint centre sits inside the sprite, in px -
            # the blitter needs this to place a 4-tall pine on a 1-tall cell
            "anchor_x": px_w // 2,
            "anchor_y": px_h - TILE_H // 2,
        }
        print(f"[fishcli] baked {name} -> {path} ({px_w}x{px_h})")

    meta = {
        "tile_w": TILE_W,
        "tile_h": TILE_H,
        "elevation_deg": ANGLE,
        "yaw_deg": 45.0,
        "projection": "orthographic",
        "sprites": atlas,
    }
    with open(os.path.join(OUT, "atlas.json"), "w") as f:
        json.dump(meta, f, indent=2)
    print(f"[fishcli] wrote {os.path.join(OUT, 'atlas.json')}")


if __name__ == "__main__":
    bake()
