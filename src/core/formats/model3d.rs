//! 3D models, and 3D programs' scenes, shown by the preview they carry.
use super::Family;
use crate::core::model::AssetKind;

/// Extensions shown in Curio's built-in 3D viewer and measured by its native reader.
pub const VIEWER_EXTS: &[&str] = &["stl", "3mf", "ply", "glb", "obj", "gltf", "fbx", "dae", "3ds"];

pub const FAMILY: Family = Family {
    id: "model",
    name: "3D models",
    description: "Shows STL, 3MF, OBJ, glTF, FBX, Collada, 3DS and PLY models with their textures, to turn and zoom, and reads their triangles and size for search and filters.",
    icon: "cube",
    kind: AssetKind::Model3d,
    exts: &[
        "glb", "gltf", "obj", "stl", "3mf", "ply", "fbx", "3ds", "dae", "ifc",
    ],
};

/// Apart from the models, so switching their entry off leaves these their pictures.
pub const SCENES: Family = Family {
    id: "scene",
    name: "3D scenes",
    description: "Blender and Cinema 4D files, shown by the preview they carry.",
    icon: "box",
    kind: AssetKind::Model3d,
    exts: &["blend", "c4d"],
};
