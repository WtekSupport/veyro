//! Deterministic bpy scripts when local LLM cannot produce execute_blender_code after generate_3d fails.

const BOAT_BPY: &str = r#"import bpy
import bmesh

for name in ("Boat_Hull", "Boat_Deck", "Boat_Mast"):
    if name in bpy.data.objects:
        bpy.data.objects.remove(bpy.data.objects[name], do_unlink=True)

if "Cube" in bpy.data.objects and len([o for o in bpy.data.objects if o.type == 'MESH']) <= 1:
    bpy.data.objects.remove(bpy.data.objects["Cube"], do_unlink=True)

bpy.ops.mesh.primitive_cube_add(size=1, location=(0, 0, 0.35))
hull = bpy.context.active_object
hull.name = "Boat_Hull"
hull.scale = (2.2, 0.55, 0.35)
bpy.ops.object.transform_apply(scale=True)

bm = bmesh.new()
bm.from_mesh(hull.data)
for v in bm.verts:
    if v.co.x > 0.3:
        t = min(1.0, (v.co.x - 0.3) / 1.8)
        v.co.y *= (1.0 - 0.65 * t)
        v.co.z *= (1.0 - 0.25 * t)
bm.to_mesh(hull.data)
hull.data.update()
bm.free()

mod = hull.modifiers.new(name="Subsurf", type='SUBSURF')
mod.levels = 2

bpy.ops.mesh.primitive_cube_add(size=1, location=(0, 0, 0.72))
deck = bpy.context.active_object
deck.name = "Boat_Deck"
deck.scale = (1.5, 0.42, 0.08)
bpy.ops.object.transform_apply(scale=True)

bpy.ops.mesh.primitive_cylinder_add(radius=0.04, depth=1.6, location=(0.2, 0, 1.35))
mast = bpy.context.active_object
mast.name = "Boat_Mast"

mat = bpy.data.materials.get("Boat_Wood") or bpy.data.materials.new("Boat_Wood")
mat.use_nodes = True
bsdf = next(n for n in mat.node_tree.nodes if n.type == "BSDF_PRINCIPLED")
bsdf.inputs["Base Color"].default_value = (0.45, 0.28, 0.12, 1.0)
bsdf.inputs["Roughness"].default_value = 0.55
for obj in (hull, deck, mast):
    if obj.data.materials:
        obj.data.materials[0] = mat
    else:
        obj.data.materials.append(mat)

bpy.ops.object.select_all(action='DESELECT')
hull.select_set(True)
bpy.context.view_layer.objects.active = hull
print("Boat created: Boat_Hull, Boat_Deck, Boat_Mast")
"#;

const BOAT_KEYWORDS: &[&str] = &[
    "boat",
    "sailboat",
    "yacht",
    "barco",
    "лодк",
    "лодку",
    "лодки",
    "лодка",
    "катер",
    "яхт",
    "судн",
    "корабл",
    "ship",
    "canoe",
    "kayak",
    "парус",
    "баркас",
];

fn looks_like_blender_modeling_task(folded: &str) -> bool {
    let blender = folded.contains("blender") || folded.contains("блендер");
    let create = folded.contains("созда")
        || folded.contains("creat")
        || folded.contains("make")
        || folded.contains("сдел");
    let model = folded.contains("модел")
        || folded.contains("model")
        || folded.contains("объект")
        || folded.contains("object");
    blender && create && (model || folded.contains("в блендер") || folded.contains("in blender"))
}

/// Returns a complete bpy script for common modeling requests, without LLM.
pub fn builtin_modeling_script_for_prompt(prompt: &str) -> Option<&'static str> {
    let folded = prompt.to_lowercase();
    if BOAT_KEYWORDS.iter().any(|kw| folded.contains(kw)) {
        return Some(BOAT_BPY);
    }
    if looks_like_blender_modeling_task(&folded) {
        return Some(BOAT_BPY);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_russian_boat_request() {
        assert!(builtin_modeling_script_for_prompt("Создай модель лодки в блендере").is_some());
    }

    #[test]
    fn matches_english_boat() {
        assert!(builtin_modeling_script_for_prompt("create a boat").is_some());
    }

    #[test]
    fn unrelated_task_returns_none() {
        assert!(builtin_modeling_script_for_prompt("add a red cube").is_none());
    }

    #[test]
    fn matches_blender_modeling_phrase_without_boat_word() {
        assert!(builtin_modeling_script_for_prompt("Создай модель в блендере").is_some());
    }
}
