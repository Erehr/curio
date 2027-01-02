# 3D models

Curio opens 3D models in its built-in viewer, draws their thumbnails, keeps their material and buffer files with them and reads their geometry and size.

## Formats

| Extension | Description | Automatic companion rule |
|---|---|---|
| `.stl` | Binary and ASCII stereolithography meshes (3D printing) | - |
| `.3mf` | 3D Manufacturing Format (units and multi-object meshes) | - |
| `.ply` | Polygon File Format (vertex colors and scanned meshes) | - |
| `.glb` | Self-contained binary glTF 2.0 (materials and embedded textures) | - |
| `.obj` | Wavefront OBJ geometry | `{stem}.mtl` (materials) |
| `.gltf` | JSON glTF 2.0 scenes | `{stem}.bin` (buffers) |
| `.fbx` | Autodesk FBX 7.0 and newer, binary or text | - |
| `.dae` | Collada scenes | - |
| `.3ds` | 3D Studio meshes | - |

FBX, Collada and 3DS scenes are shown without their lights, cameras and animations. IFC files are indexed under the same type and open in their default app.

Double-click any supported model to open it in the **3D models** viewer screen.

## Camera

- **Orbit**: Left-drag to rotate the camera around the model.
- **Pan**: Right-drag or middle-drag to shift the pivot point.
- **Zoom**: Scroll the mouse wheel to zoom in and out.
- **Fit to view**: Click **Fit** in the toolbar or press ++f++ to recenter and frame the model.
- **Up-axis orientation**: Open the **Appearance** toolbar popover to switch between Y-up and Z-up for CAD and 3D-printing exports.

## Shading

Control viewport overlays from the viewer toolbar or single-key shortcuts (customizable in **Settings › Shortcuts**):

| Control | Default key | Effect |
|---|---|---|
| **Fit** | ++f++ | Recenters camera and frames the bounding box |
| **Floor grid** | ++g++ | Toggles the reference floor grid beneath the model |
| **Edges** | ++e++ | Toggles wireframe edge overlay over faces |
| **Textures** | ++t++ | Toggles material image textures on or off |
| **Next shading** | ++s++ | Cycles **Materials**, **Plain**, **Normals** and **Wireframe** |

The **Appearance** popover also adjusts lighting, background and shading preferences.

## Geometry

Curio reads each supported mesh in the background and populates the **Model** widget, a **Triangles** sort option and a **Textured models** preset in the **Filter bar**:

| Field | Type | Notes |
|---|---|---|
| **Triangles** (`model_triangles`) | Whole number | Total triangle face count; also available in **Sort by** |
| **Width (mm)** (`model_width`) | Decimal number | Grouped under the **Model size (mm)** filter |
| **Depth (mm)** (`model_depth`) | Decimal number | Grouped under the **Model size (mm)** filter |
| **Height (mm)** (`model_height`) | Decimal number | Height along the standing axis; grouped under **Model size (mm)** |
| **Volume (cm³)** (`model_volume`) | Decimal number | Volume of a closed model. Left out for models with holes and for compressed glTF |
| **Model unit** (`model_unit`) | Single choice | `µm`, `mm`, `cm`, `m`, `in`, `ft` (files without declared units default to `mm`) |
| **Textured** (`model_textured`) | Yes / No | True when materials reference image textures |
| **Vertices** (`model_vertices`) | Whole number | *Off by default.* Enable in **Settings › Fields** to filter or search by vertex count |
| **Objects** (`model_objects`) | Whole number | *Off by default.* Separate meshes or objects inside the file |

## Companions

When opening `.obj`, `.gltf`, `.fbx`, `.dae` or `.3ds` assets, Curio serves sibling files relative to the primary model. `.mtl` material files, `.bin` geometry buffers and referenced textures in the same folder load automatically in both the viewer and thumbnailer. Textures are also found in a folder beside the model named `textures`, `texture`, `tex`, `maps`, `images`, `materials` or `{stem}.fbm`, whatever path the model names.

Because `.obj` + `.mtl` and `.gltf` + `.bin` are registered companion rules, Curio keeps them grouped as one asset during imports, folder moves, renames and exports. The model refers to these files by name, so renaming the asset renames the model file alone.

Copying or moving a single model into the library brings its grouped `.mtl` or `.bin` along, but not its textures. Curio says when a model uses files that weren't copied. Add the model's whole folder to bring them, or link the folder. A model whose texture is missing is shown without it.

## Troubleshooting

- **WebGL required**: Both the 3D viewer and hidden thumbnail generator require WebGL inside the WebView. If hardware acceleration or GPU drivers fail, thumbnails may fail to render.
- **Inspecting failures**: Check **Settings › Fields** or [`field.failures`](../../api/operations/field.md#field-failures) for corrupt or unreadable meshes. After restoring missing `.bin` or `.mtl` companions, run **More › Refresh thumbnail** or **More › Rescan metadata** from the context menu.
