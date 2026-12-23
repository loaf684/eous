use super::*;

/// End-to-end checks against a synthetic mod folder: real INI text, real
/// `.buf`/`.ib`/`.dds` bytes on disk, through the same `build_preview` the UI
/// calls. Unit tests on the individual decoders cannot catch a wrong resource
/// classification, texture pick, or part split.
#[cfg(test)]
mod pipeline_tests {
    use super::*;
    use crate::mesh_loader::optimize::IndexFormat;

    struct Scratch {
        root: PathBuf,
        folder: String,
        dir: PathBuf,
    }

    impl Scratch {
        fn new(name: &str) -> Self {
            use std::sync::atomic::{AtomicU32, Ordering};
            static NEXT: AtomicU32 = AtomicU32::new(0);

            // Tests run in parallel, so each scratch folder needs its own root.
            let unique = NEXT.fetch_add(1, Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!(
                "zzmm-preview-{}-{unique}-{name}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&root);
            let dir = root.join(name);
            fs::create_dir_all(&dir).expect("mod folder");
            Self {
                root,
                folder: name.to_string(),
                dir,
            }
        }

        /// The app config folder the toggle store lives in.
        fn config_dir(&self) -> PathBuf {
            self.root.join("config")
        }

        fn write(&self, relative: &str, bytes: &[u8]) {
            let path = self.dir.join(relative.replace('/', "\\"));
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).expect("parent folder");
            }
            fs::write(path, bytes).expect("write file");
        }

        fn write_text(&self, relative: &str, text: &str) {
            self.write(relative, text.as_bytes());
        }

        fn build(&self) -> AppResult<MeshPreview> {
            build_preview(&self.root, &self.folder, None, true)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    /// Positions packed into 40-byte ZZZ-style vertices with zero padding.
    fn position_buf(vertices: &[[f32; 3]]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for vertex in vertices {
            for value in vertex {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            bytes.extend_from_slice(&[0u8; 28]);
        }
        bytes
    }

    fn u16_indices(indices: &[u16]) -> Vec<u8> {
        indices.iter().flat_map(|i| i.to_le_bytes()).collect()
    }

    /// Uncompressed 2x2 BGRA8 DDS with explicit masks, so `parse` sees the
    /// same pixel format a hand-made texture swap ships.
    fn bgra_dds(pixels: &[[u8; 4]; 4]) -> Vec<u8> {
        let mut bytes = vec![0u8; 128];
        bytes[0..4].copy_from_slice(b"DDS ");
        bytes[4..8].copy_from_slice(&124u32.to_le_bytes());
        bytes[12..16].copy_from_slice(&2u32.to_le_bytes());
        bytes[16..20].copy_from_slice(&2u32.to_le_bytes());
        bytes[76..80].copy_from_slice(&8u32.to_le_bytes());
        bytes[84..88].copy_from_slice(&[0, 0, 0, 0]);
        bytes[88..92].copy_from_slice(&32u32.to_le_bytes());
        bytes[92..96].copy_from_slice(&0x00FF_0000u32.to_le_bytes());
        bytes[96..100].copy_from_slice(&0x0000_FF00u32.to_le_bytes());
        bytes[100..104].copy_from_slice(&0x0000_00FFu32.to_le_bytes());
        bytes[104..108].copy_from_slice(&0xFF00_0000u32.to_le_bytes());
        for &[r, g, b, a] in pixels {
            bytes.extend_from_slice(&[b, g, r, a]);
        }
        bytes
    }

    /// Decode one of a part's binary streams with meshoptimizer's decoder.
    fn vertex_stream<T: Clone + Default>(bytes: &[u8], count: usize) -> Vec<T> {
        meshopt::decode_vertex_buffer::<T>(bytes, count).expect("encoded vertex stream")
    }

    fn positions(part: &MeshPart) -> Vec<[f32; 3]> {
        vertex_stream(&part.positions, part.vertex_count as usize)
    }

    fn normals(part: &MeshPart) -> Vec<[f32; 3]> {
        vertex_stream(&part.normals, part.vertex_count as usize)
    }

    fn uvs(part: &MeshPart) -> Vec<[f32; 2]> {
        vertex_stream(&part.uvs, part.vertex_count as usize)
    }

    fn indices(part: &MeshPart) -> Vec<u32> {
        let count = part.triangle_count as usize * 3;

        match part.index_format {
            IndexFormat::U16 => meshopt::decode_index_buffer::<u16>(&part.indices, count)
                .expect("encoded index buffer")
                .into_iter()
                .map(u32::from)
                .collect(),
            IndexFormat::U32 => {
                meshopt::decode_index_sequence::<u32>(&part.indices, count)
                    .expect("encoded index buffer")
            }
        }
    }

    const BASIC_INI: &str = "\
[ResourceMyPropPosition]
filename = MyPropPosition.buf
stride = 40

[ResourceMyPropTexcoord]
filename = MyPropTexcoord.buf
stride = 20

[ResourceMyPropIB]
filename = MyProp.ib
format = DXGI_FORMAT_R16_UINT

[ResourceMyPropDiffuse]
filename = MyPropDiffuse.dds

[TextureOverrideMyProp]
hash = 12345678
vb0 = ResourceMyPropPosition
ib = ResourceMyPropIB
ps-t0 = ResourceMyPropDiffuse
drawindexed = 3, 0, 0
";

    fn basic_mod() -> Scratch {
        let scratch = Scratch::new("MyProp");
        scratch.write_text("MyProp.ini", BASIC_INI);
        scratch.write(
            "MyPropPosition.buf",
            &position_buf(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]),
        );
        // f32 UV pairs at the start of a 20-byte texcoord vertex.
        let mut texcoord = Vec::new();
        for uv in [[0.0f32, 0.0f32], [0.5, 0.25], [1.0, 1.0]] {
            for value in uv {
                texcoord.extend_from_slice(&value.to_le_bytes());
            }
            texcoord.extend_from_slice(&[0u8; 12]);
        }
        scratch.write("MyPropTexcoord.buf", &texcoord);
        scratch.write("MyProp.ib", &u16_indices(&[0, 1, 2]));
        scratch.write(
            "MyPropDiffuse.dds",
            &bgra_dds(&[[255, 0, 0, 255]; 4]),
        );
        scratch
    }

    #[test]
    fn builds_one_textured_part_from_a_declared_mod() {
        let scratch = basic_mod();
        let preview = scratch.build().expect("preview");

        assert_eq!(preview.parts.len(), 1);
        let part = &preview.parts[0];
        assert_eq!(part.vertex_count, 3);
        assert_eq!(part.triangle_count, 1);
        assert!(part.texture.is_some(), "diffuse was not decoded");
        assert!(
            !preview.textures[part.texture.as_deref().expect("key")].has_alpha,
            "an opaque diffuse is not an alpha cutout"
        );
        assert!(!preview.toggles_applied);

        assert_eq!(
            positions(part),
            vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]
        );
        assert_eq!(indices(part), vec![0, 1, 2]);
        // The UV pair must come from the texcoord buffer, not zeros.
        assert_eq!(
            uvs(part),
            vec![[0.0, 0.0], [0.5, 0.25], [1.0, 1.0]]
        );
        // Normals are computed in Rust and normalised.
        let computed = normals(part);
        assert_eq!(computed.len(), 3);
        let normal = computed[0];
        let length = (normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2]).sqrt();
        assert!((length - 1.0).abs() < 1e-5);
    }

    #[test]
    fn flags_alpha_cutouts_of_a_partial_alpha_texture() {
        let scratch = basic_mod();
        // One transparent texel makes the whole diffuse a cutout candidate, the
        // way hair/lace atlases are packed.
        scratch.write(
            "MyPropDiffuse.dds",
            &bgra_dds(&[[255, 0, 0, 255], [0, 255, 0, 0], [0, 0, 255, 255], [255, 255, 0, 255]]),
        );

        let preview = scratch.build().expect("preview");
        let part = &preview.parts[0];
        let key = part.texture.as_deref().expect("diffuse was not decoded");
        assert!(preview.textures[key].has_alpha);
    }

    #[test]
    fn decodes_a_shared_atlas_once_and_lets_parts_point_at_it() {
        // Two components painted from one file used to carry a copy of the image
        // each: the payload now holds every decoded texture once, keyed, and the
        // parts reference it.
        let scratch = Scratch::new("Shared");
        scratch.write_text(
            "Shared.ini",
            "[ResourceSharedPosition]\nfilename = SharedPosition.buf\nstride = 40\n\n\
             [ResourceSharedTexcoord]\nfilename = SharedTexcoord.buf\nstride = 20\n\n\
             [ResourceSharedPosB]\nfilename = SharedPosB.buf\nstride = 40\n\n\
             [ResourceSharedIBA]\nfilename = SharedA.ib\nformat = DXGI_FORMAT_R16_UINT\n\n\
             [ResourceSharedIBB]\nfilename = SharedB.ib\nformat = DXGI_FORMAT_R16_UINT\n\n\
             [ResourceSharedDiffuse]\nfilename = SharedDiffuse.dds\n\n\
             [TextureOverrideSharedA]\nvb0 = ResourceSharedPosition\nib = ResourceSharedIBA\n\
             ps-t0 = ResourceSharedDiffuse\ndrawindexed = 3, 0, 0\n\n\
             [TextureOverrideSharedB]\nvb0 = ResourceSharedPosB\nib = ResourceSharedIBB\n\
             ps-t0 = ResourceSharedDiffuse\ndrawindexed = 3, 0, 0\n",
        );
        scratch.write(
            "SharedPosition.buf",
            &position_buf(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]),
        );
        scratch.write(
            "SharedPosB.buf",
            &position_buf(&[[0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [0.0, 1.0, 1.0]]),
        );
        let mut texcoord = Vec::new();
        for uv in [[0.0f32, 0.0f32], [0.5, 0.25], [1.0, 1.0]] {
            for value in uv {
                texcoord.extend_from_slice(&value.to_le_bytes());
            }
            texcoord.extend_from_slice(&[0u8; 12]);
        }
        scratch.write("SharedTexcoord.buf", &texcoord);
        scratch.write("SharedA.ib", &u16_indices(&[0, 1, 2]));
        scratch.write("SharedB.ib", &u16_indices(&[0, 1, 2]));
        scratch.write("SharedDiffuse.dds", &bgra_dds(&[[255, 0, 0, 255]; 4]));

        let preview = scratch.build().expect("preview");
        assert_eq!(preview.parts.len(), 2);
        assert_eq!(preview.textures.len(), 1, "the atlas must be carried once");
        let key = preview.parts[0].texture.clone().expect("diffuse");
        assert_eq!(preview.parts[1].texture.as_deref(), Some(key.as_str()));
    }

    /// A BC6H DDS in mode 15 (16-bit endpoints), the mode the decoder rejects.
    fn bc6_mode_fifteen_dds() -> Vec<u8> {
        let mut bytes = vec![0u8; 128];
        bytes[0..4].copy_from_slice(b"DDS ");
        bytes[4..8].copy_from_slice(&124u32.to_le_bytes());
        bytes[12..16].copy_from_slice(&4u32.to_le_bytes());
        bytes[16..20].copy_from_slice(&4u32.to_le_bytes());
        bytes[84..88].copy_from_slice(b"DX10");
        bytes.extend(95u32.to_le_bytes()); // DXGI_FORMAT_BC6H_UF16
        bytes.extend(vec![0u8; 16]);
        let mut block = [0u8; 16];
        block[0] = 0b0000_1111;
        bytes.extend(block);
        bytes
    }

    #[test]
    fn reports_a_texture_that_cannot_be_decoded() {
        // The part must still build (drawn untextured) and the warning must say
        // why, instead of the preview failing or the texture being applied as if
        // it decoded.
        let scratch = basic_mod();
        scratch.write("MyPropDiffuse.dds", &bc6_mode_fifteen_dds());

        let preview = scratch.build().expect("preview");
        assert_eq!(preview.parts.len(), 1);
        assert!(preview.parts[0].texture.is_none(), "texture was applied");
        assert!(
            preview
                .warnings
                .iter()
                .any(|warning| warning.starts_with("texture could not be decoded")),
            "{:?}",
            preview.warnings
        );
    }

    #[test]
    fn applies_a_modding_studio_recolour_to_the_part_that_runs_it() {
        // Shape of a Modding Studio mod: the tool declares the pass's constants
        // and runs one command list per recoloured object. The preview must
        // paint the part with the transformed texel, not the file's raw colour.
        let scratch = Scratch::new("Recolor");
        scratch.write_text(
            "Recolor.ini",
            "[Constants]\n\
             global $ms_color_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa_mode = 0\n\
             global $ms_color_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa_hue = 0.5\n\
             global $ms_color_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa_saturation = 0\n\
             global $ms_color_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa_lightness = 0.2\n\
             global $ms_color_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa_strength = 1\n\
             global $ms_color_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa_contrast = 0.5\n\
             global $ms_color_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa_shadow_r = 0.03\n\
             global $ms_color_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa_shadow_g = 0.03\n\
             global $ms_color_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa_shadow_b = 0.03\n\
             global $ms_color_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa_highlight_r = 1\n\
             global $ms_color_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa_highlight_g = 1\n\
             global $ms_color_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa_highlight_b = 1\n\n\
             [CommandListMSColor_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa]\n\
             ResourceMSColorTarget = null\n\n\
             [ResourceRecolorPosition]\nfilename = RecolorPosition.buf\nstride = 40\n\n\
             [ResourceRecolorIB]\nfilename = Recolor.ib\nformat = DXGI_FORMAT_R16_UINT\n\n\
             [ResourceRecolorDiffuse]\nfilename = RecolorDiffuse.dds\n\n\
             [TextureOverrideRecolor]\nvb0 = ResourceRecolorPosition\nib = ResourceRecolorIB\n\
             Resource\\ZZMI\\Diffuse = ref ResourceRecolorDiffuse\n\
             run = CommandListMSColor_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n\
             drawindexed = 3, 0, 0\n",
        );
        scratch.write(
            "RecolorPosition.buf",
            &position_buf(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]),
        );
        scratch.write("Recolor.ib", &u16_indices(&[0, 1, 2]));
        scratch.write("RecolorDiffuse.dds", &bgra_dds(&[[255, 0, 0, 255]; 4]));

        let preview = scratch.build().expect("preview");
        let recolor = preview.parts[0].recolor.clone().expect("recolour pass");
        assert_eq!(recolor.mode, 0.0);
        assert_eq!(recolor.saturation, 0.0);
        assert_eq!(recolor.lightness, 0.2);
        assert_eq!(recolor.strength, 1.0);
        assert_eq!(recolor.contrast, 0.5);
        assert_eq!(recolor.shadow, [0.03, 0.03, 0.03]);
        assert_eq!(recolor.highlight, [1.0, 1.0, 1.0]);
    }

    #[test]
    fn leaves_the_texel_alone_when_the_recolour_gate_is_closed() {
        // The pass only runs in game while its gate holds: strength 0 - or the
        // untouched HSL triple the tool's reset writes - means the mod is not
        // recolouring anything, so the preview must show the raw texture.
        let scratch = Scratch::new("RecolorOff");
        scratch.write_text(
            "RecolorOff.ini",
            "[Constants]\n\
             global $ms_color_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb_mode = 0\n\
             global $ms_color_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb_hue = 0.5\n\
             global $ms_color_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb_saturation = 0.5\n\
             global $ms_color_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb_lightness = 0.5\n\
             global $ms_color_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb_strength = 1\n\
             global $ms_color_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb_contrast = 0.5\n\
             global $ms_color_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb_shadow_r = 0\n\
             global $ms_color_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb_shadow_g = 0\n\
             global $ms_color_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb_shadow_b = 0\n\
             global $ms_color_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb_highlight_r = 1\n\
             global $ms_color_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb_highlight_g = 1\n\
             global $ms_color_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb_highlight_b = 1\n\n\
             [CommandListMSColor_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb]\n\
             ResourceMSColorTarget = null\n\n\
             [ResourceRecolorOffPosition]\nfilename = RecolorOffPosition.buf\nstride = 40\n\n\
             [ResourceRecolorOffIB]\nfilename = RecolorOff.ib\nformat = DXGI_FORMAT_R16_UINT\n\n\
             [ResourceRecolorOffDiffuse]\nfilename = RecolorOffDiffuse.dds\n\n\
             [TextureOverrideRecolorOff]\nvb0 = ResourceRecolorOffPosition\n\
             ib = ResourceRecolorOffIB\n\
             Resource\\ZZMI\\Diffuse = ref ResourceRecolorOffDiffuse\n\
             run = CommandListMSColor_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\n\
             drawindexed = 3, 0, 0\n",
        );
        scratch.write(
            "RecolorOffPosition.buf",
            &position_buf(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]),
        );
        scratch.write("RecolorOff.ib", &u16_indices(&[0, 1, 2]));
        scratch.write("RecolorOffDiffuse.dds", &bgra_dds(&[[255, 0, 0, 255]; 4]));

        let preview = scratch.build().expect("preview");
        assert!(preview.parts[0].recolor.is_none());
    }

    #[test]
    fn clamps_a_draw_that_asks_for_more_indices_than_the_buffer_holds() {
        // S11 shape: `drawindexed = 70221` against a 69273-index dump. The game
        // still draws the buffer, so the preview must render the part that
        // exists instead of dropping the whole mesh.
        let scratch = Scratch::new("Clamped");
        scratch.write_text(
            "Clamped.ini",
            "[ResourceClampedPosition]\nfilename = ClampedPosition.buf\nstride = 40\n\n\
             [ResourceClampedIB]\nfilename = Clamped.ib\nformat = DXGI_FORMAT_R16_UINT\n\n\
             [TextureOverrideClamped]\nib = ResourceClampedIB\ndrawindexed = 9, 0, 0\n",
        );
        scratch.write(
            "ClampedPosition.buf",
            &position_buf(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]),
        );
        // Three indices where the INI asks for nine.
        scratch.write("Clamped.ib", &u16_indices(&[0, 1, 2]));

        let preview = scratch.build().expect("preview");
        assert_eq!(preview.parts.len(), 1, "{:?}", preview.parts);
        assert_eq!(preview.parts[0].triangle_count, 1);
        assert!(
            preview
                .warnings
                .iter()
                .any(|warning| warning.contains("rendered the 3 that fit")),
            "{:?}",
            preview.warnings
        );
    }

    #[test]
    fn saves_toggle_values_where_the_game_reads_them() {
        let mods = std::env::temp_dir().join(format!("zzmm-save-{}", std::process::id()));
        let root = mods.join("SaveMod");
        let _ = std::fs::remove_dir_all(&mods);
        fs::create_dir_all(&root).expect("mod dir");
        fs::write(
            root.join("SaveMod.ini"),
            "[Constants]\n\
             global persist $jacket = 1\n\
             \n\
             [TextureOverrideBody]\n\
             if $jacket == 1\n\
             \tvb0 = ResourceJacketOn\n\
             endif\n",
        )
        .expect("ini");
        // The loader's user state, with another mod's value that must survive.
        fs::write(
            mods.join("d3dx_user.ini"),
            "; header\n[Constants]\n$\\mods\\other\\x.ini\\jacket = 1\n",
        )
        .expect("user ini");

        let saved = write_preview_toggles(
            &mods,
            &mods.join("config"),
            "SaveMod",
            &[
                PreviewToggleValue {
                    name: "Jacket".to_string(),
                    value: "0".to_string(),
                },
                PreviewToggleValue {
                    name: "NotMine".to_string(),
                    value: "1".to_string(),
                },
            ],
        )
        .expect("saved");

        assert_eq!(saved.written.len(), 1, "{saved:?}");
        assert_eq!(saved.missing, vec!["NotMine".to_string()]);
        assert!(saved.backup.is_some(), "a save keeps a backup");

        let content = fs::read_to_string(mods.join("d3dx_user.ini")).expect("read");
        assert!(
            content.contains("$\\mods\\savemod\\savemod.ini\\jacket = 0"),
            "{content}"
        );
        assert!(
            content.contains("$\\mods\\other\\x.ini\\jacket = 1"),
            "another mod's line survives"
        );
        assert!(content.starts_with("; header"), "comments survive");

        let _ = std::fs::remove_dir_all(&mods);
    }

    #[test]
    fn a_saved_toggle_is_read_back_as_the_selected_variant() {
        // The claim the feature makes: save in the preview, reload, and the
        // preview (and therefore the game) starts on the saved variant.
        let scratch = Scratch::new("HatMod");
        scratch.write_text(
            "HatMod.ini",
            "[Constants]\n\
             global persist $show_hat = 0\n\
             \n\
             [ResourceHatOffPosition]\nfilename = HatOffPosition.buf\nstride = 40\n\n\
             [ResourceHatOnPosition]\nfilename = HatOnPosition.buf\nstride = 40\n\n\
             [ResourceHatIB]\nfilename = Hat.ib\nformat = DXGI_FORMAT_R16_UINT\n\n\
             [TextureOverrideHat]\n\
             if $show_hat == 0\n\
             \tvb0 = ResourceHatOffPosition\n\
             \tib = ResourceHatIB\n\
             \tdrawindexed = 3, 0, 0\n\
             else\n\
             \tvb0 = ResourceHatOnPosition\n\
             \tib = ResourceHatIB\n\
             \tdrawindexed = 3, 0, 0\n\
             endif\n",
        );
        scratch.write(
            "HatOffPosition.buf",
            &position_buf(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]),
        );
        scratch.write(
            "HatOnPosition.buf",
            &position_buf(&[[0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [0.0, 1.0, 1.0]]),
        );
        scratch.write("Hat.ib", &u16_indices(&[0, 1, 2]));
        // The loader's user state, in the CRLF style 3DMigoto writes.
        scratch.write("d3dx_user.ini", b"; header\r\n[Constants]\r\n");

        let before = scratch.build().expect("baseline preview");
        assert_eq!(before.parts[0].name, "HatOff");

        let saved = write_preview_toggles(
            &scratch.root,
            &scratch.config_dir(),
            &scratch.folder,
            &[PreviewToggleValue {
                name: "Show_Hat".to_string(),
                value: "1".to_string(),
            }],
        )
        .expect("saved");
        assert_eq!(saved.written.len(), 1, "{saved:?}");
        assert!(saved.missing.is_empty() && saved.ambiguous.is_empty());

        // Reload: no overrides, only what the save wrote.
        let after = scratch.build().expect("preview after save");
        assert_eq!(after.parts[0].name, "HatOn", "{:?}", after.parts);
        assert!(after.toggles_applied, "the saved state drove the build");

        // The file kept its CRLF style and the untouched lines.
        let written = fs::read(scratch.dir.join("d3dx_user.ini")).expect("read user ini");
        let text = String::from_utf8(written).expect("utf8");
        assert!(text.contains("\r\n"), "CRLF preserved");
        assert_eq!(
            text.matches("\n").count(),
            text.matches("\r\n").count(),
            "no bare LF introduced"
        );
        assert!(text.starts_with("; header"));
    }

    #[test]
    fn a_toggle_declared_by_two_inis_is_reported_as_ambiguous() {
        let mods = std::env::temp_dir().join(format!("zzmm-ambig-{}", std::process::id()));
        let root = mods.join("AmbigMod");
        let _ = std::fs::remove_dir_all(&mods);
        fs::create_dir_all(&root).expect("mod dir");
        for name in ["a.ini", "b.ini"] {
            fs::write(
                root.join(name),
                "[Constants]\n global persist $jacket = 1\n",
            )
            .expect("ini");
        }
        fs::write(mods.join("d3dx_user.ini"), "[Constants]\n").expect("user ini");

        let result = write_preview_toggles(
            &mods,
            &mods.join("config"),
            "AmbigMod",
            &[PreviewToggleValue {
                name: "jacket".to_string(),
                value: "0".to_string(),
            }],
        );
        assert!(result.is_err(), "ambiguous namespace must not be guessed");

        let _ = std::fs::remove_dir_all(&mods);
    }

    /// INI with both variants of `$show_hat` behind a real `[Key*]` control, so
    /// a stored value is offered and applied.
    fn hat_mod(name: &str) -> Scratch {
        let scratch = Scratch::new(name);
        scratch.write_text(
            &format!("{name}.ini"),
            "[Constants]\n\
             global persist $show_hat = 0\n\
             \n\
             [ResourceHatOffPosition]\nfilename = HatOffPosition.buf\nstride = 40\n\n\
             [ResourceHatOnPosition]\nfilename = HatOnPosition.buf\nstride = 40\n\n\
             [ResourceHatIB]\nfilename = Hat.ib\nformat = DXGI_FORMAT_R16_UINT\n\n\
             [KeyToggleHat]\nkey = VK_F1\ntype = cycle\n$show_hat = 1\n\n\
             [TextureOverrideHat]\n\
             if $show_hat == 0\n\
             \tvb0 = ResourceHatOffPosition\n\
             \tib = ResourceHatIB\n\
             \tdrawindexed = 3, 0, 0\n\
             else\n\
             \tvb0 = ResourceHatOnPosition\n\
             \tib = ResourceHatIB\n\
             \tdrawindexed = 3, 0, 0\n\
             endif\n",
        );
        scratch.write(
            "HatOffPosition.buf",
            &position_buf(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]),
        );
        scratch.write(
            "HatOnPosition.buf",
            &position_buf(&[[0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [0.0, 1.0, 1.0]]),
        );
        scratch.write("Hat.ib", &u16_indices(&[0, 1, 2]));
        fs::write(scratch.root.join("d3dx_user.ini"), "[Constants]\n").expect("user ini");
        scratch
    }

    #[test]
    fn a_stored_toggle_survives_the_game_rewriting_its_file() {
        let scratch = hat_mod("PersistMod");

        let saved = write_preview_toggles(
            &scratch.root,
            &scratch.config_dir(),
            &scratch.folder,
            &[PreviewToggleValue {
                name: "show_hat".to_string(),
                value: "1".to_string(),
            }],
        )
        .expect("saved");
        assert_eq!(saved.written.len(), 1, "{saved:?}");

        // Reloading from disk (a restart, a switch back) must return the value.
        let state =
            read_preview_toggles(&scratch.root, &scratch.config_dir(), &scratch.folder)
                .expect("state");
        assert_eq!(
            state.values,
            vec![PreviewToggleValue {
                name: "show_hat".to_string(),
                value: "1".to_string(),
            }]
        );
        assert!(state.migrated.is_empty(), "{state:?}");
        assert!(state.dropped.is_empty(), "{state:?}");

        // 3DMigoto rewrites `d3dx_user.ini` while the game runs. The app's own
        // copy keeps the value, so the preview still shows the chosen variant.
        fs::write(scratch.root.join("d3dx_user.ini"), "[Constants]\n").expect("rewrite");
        let state =
            read_preview_toggles(&scratch.root, &scratch.config_dir(), &scratch.folder)
                .expect("state");
        assert_eq!(state.values.len(), 1, "{state:?}");
        assert_eq!(state.values[0].value, "1");

        // And the value the app hands back is the one the preview renders with.
        let preview = build_preview(
            &scratch.root,
            &scratch.folder,
            Some(state.values.clone()),
            true,
        )
        .expect("preview");
        assert_eq!(preview.parts[0].name, "HatOn", "{:?}", preview.parts);
    }

    #[test]
    fn a_stored_value_the_mod_no_longer_declares_is_not_read_back() {
        let scratch = hat_mod("StaleMod");

        // One value for a variable the mod dropped, one for a variable that
        // moved to a different INI: neither may resurface.
        let store_path = toggles::path_in(&scratch.config_dir());
        let mut store = toggles::load(&store_path);
        store.set("StaleMod", "StaleMod.ini", "jacket", "1");
        store.set("StaleMod", "old.ini", "show_hat", "1");
        toggles::save(&store_path, &store).expect("save");

        let state =
            read_preview_toggles(&scratch.root, &scratch.config_dir(), &scratch.folder)
                .expect("state");
        assert!(state.values.is_empty(), "{state:?}");
        assert_eq!(
            state.dropped,
            vec!["jacket".to_string(), "show_hat".to_string()]
        );

        // Pruned, not just filtered, so it cannot resurface on a later read.
        let reloaded = toggles::load(&store_path);
        assert!(
            reloaded.entries("StaleMod").is_empty(),
            "{:?}",
            reloaded.entries("StaleMod")
        );

        // A newly declared toggle starts from the mod's own default, not the
        // stale value: the preview draws the INI default variant.
        let preview = build_preview(&scratch.root, &scratch.folder, None, true).expect("preview");
        assert_eq!(preview.parts[0].name, "HatOff", "{:?}", preview.parts);
    }

    #[test]
    fn values_written_before_the_store_existed_are_adopted() {
        let scratch = hat_mod("LegacyMod");
        // A value the app wrote into the game's file before this store existed.
        fs::write(
            scratch.root.join("d3dx_user.ini"),
            "[Constants]\n$\\mods\\legacymod\\legacymod.ini\\show_hat = 1\n",
        )
        .expect("user ini");

        let state =
            read_preview_toggles(&scratch.root, &scratch.config_dir(), &scratch.folder)
                .expect("state");
        assert_eq!(state.values.len(), 1, "{state:?}");
        assert_eq!(state.values[0].value, "1");
        assert_eq!(state.migrated, vec!["show_hat".to_string()]);

        // Adopted into the store, so it survives the game rewriting its file.
        let store = toggles::load(&toggles::path_in(&scratch.config_dir()));
        assert_eq!(store.value("LegacyMod", "show_hat").as_deref(), Some("1"));

        fs::write(scratch.root.join("d3dx_user.ini"), "[Constants]\n").expect("rewrite");
        let again =
            read_preview_toggles(&scratch.root, &scratch.config_dir(), &scratch.folder)
                .expect("state");
        assert_eq!(again.values.len(), 1, "{again:?}");
        assert!(again.migrated.is_empty(), "{again:?}");
    }

    #[test]
    fn a_disabled_folder_keeps_the_same_stored_key() {
        let scratch = hat_mod("DisableMod");
        write_preview_toggles(
            &scratch.root,
            &scratch.config_dir(),
            &scratch.folder,
            &[PreviewToggleValue {
                name: "show_hat".to_string(),
                value: "1".to_string(),
            }],
        )
        .expect("saved");

        // Disabling renames the folder; the store keeps one key for it.
        let disabled = scratch.root.join("DISABLED_DisableMod");
        fs::rename(&scratch.dir, &disabled).expect("disable");
        let state = read_preview_toggles(
            &scratch.root,
            &scratch.config_dir(),
            "DISABLED_DisableMod",
        )
        .expect("state");
        assert_eq!(state.values.len(), 1, "{state:?}");
        assert_eq!(state.values[0].value, "1");

        // The game's namespace is the mod folder itself, so re-enabling reads
        // the same line instead of a second, disabled-only one.
        let user = fs::read_to_string(scratch.root.join("d3dx_user.ini")).expect("read");
        assert!(
            user.contains("$\\mods\\disablemod\\disablemod.ini\\show_hat = 1"),
            "{user}"
        );
        assert!(!user.contains("disabled_disablemod"), "{user}");
    }

    /// `Eldreda Sunbringer Night Vine`'s shape: the mod names its buffers `b004`
    /// (position) and `b005` (texcoord), so nothing in the file names pairs
    /// them. The `vb1` the draw binds is the evidence, and the preview used to
    /// paint the whole model with a single texel of its atlas.
    #[test]
    fn uv_data_comes_from_the_vertex_buffer_the_draw_bound() {
        let scratch = Scratch::new("UvFromDraw");
        scratch.write_text(
            "mesh.ini",
            "[TextureOverrideMesh]\n\n\
             hash = abc\n\
             vb0 = ref ResourcePos\n\
             vb1 = ref ResourceUv\n\
             ib = ref ResourceMeshIB\n\
             drawindexed = 6, 0, 0\n\
             \n\
             [ResourceMeshIB]\n\
             filename = b003.ib\n\
             format = DXGI_FORMAT_R16_UINT\n\
             \n\
             [ResourcePos]\n\
             filename = b004.buf\n\
             stride = 40\n\
             \n\
             [ResourceUv]\n\
             filename = b005.buf\n\
             stride = 20\n",
        );

        // Six 40-byte vertices, then a 20-byte texcoord next to them.
        scratch.write("b004.buf", &vec![0u8; 6 * 40]);

        // A 20-byte stride of which the first 8 bytes are the UV pair: the
        // values sweep the atlas, which is what the decoder insists on.
        let mut uvs = Vec::new();
        for (u, v) in [
            (0.0f32, 0.0f32),
            (0.5, 0.0),
            (1.0, 0.0),
            (0.0, 0.5),
            (0.5, 0.5),
            (1.0, 0.5),
        ] {
            uvs.extend_from_slice(&u.to_le_bytes());
            uvs.extend_from_slice(&v.to_le_bytes());
            uvs.extend_from_slice(&[0u8; 12]);
        }
        scratch.write("b005.buf", &uvs);
        scratch.write(
            "b003.ib",
            &[0u16, 1, 2, 3, 4, 5]
                .iter()
                .flat_map(|index| index.to_le_bytes())
                .collect::<Vec<u8>>(),
        );

        let preview = scratch.build().expect("preview");
        assert_eq!(preview.parts.len(), 1, "{:?}", preview.parts);
        assert!(
            !preview.parts[0].uvs.is_empty(),
            "the draw's vb1 is the texcoord: {:?}",
            preview.warnings
        );
    }

    /// Diagnostic: print the harvest's colour/hash grouping for one mod folder.
    /// `Eous_SWEEP_DIR=<Mods folder> Eous_SWEEP_ONLY=<folder> Eous_DIAG=1 cargo test --lib diag_hash_textures -- --ignored --nocapture`
    #[test]
    #[ignore = "manual: needs Eous_SWEEP_DIR and Eous_SWEEP_ONLY"]
    fn diag_hash_textures() {
        let Some(root) = std::env::var_os("Eous_SWEEP_DIR").map(PathBuf::from) else {
            return;
        };
        let folder = std::env::var("Eous_SWEEP_ONLY").unwrap_or_default();
        let dir = root.join(&folder);
        let mut parsed: Vec<ParsedIni> = Vec::new();
        for (relative, path, _size) in collect_ini_files(&dir) {
            let Ok((content, _encoding)) = text::read(&path) else {
                continue;
            };
            parsed.push((relative, path, parser::split_lines(&content)));
        }
        println!("files: {}", parsed.len());
        let mut state = ToggleState::default();
        for (_, _, lines) in &parsed {
            variants::collect_defaults(lines, &mut state);
        }
        if let Ok(raw) = std::env::var("Eous_DIAG_TOGGLE") {
            if let Some((name, value)) = raw.split_once('=') {
                state.set(name.trim(), value.trim());
                println!("TOGGLE {name}={value}");
            }
        }
        let harvest = harvest_all(&parsed, &state);


        let mut sections: Vec<&String> = harvest.section_hashes.keys().collect();
        sections.sort();
        for section in sections {
            let hash = harvest.section_hashes.get(section).cloned().unwrap_or_default();
            println!(
                "SECTION {section} hash={hash} diffuse={:?} indices={:?}",
                harvest.section_diffuse.get(section),
                harvest.section_indices.get(section)
            );
        }
        let mut indices: Vec<&String> = harvest.index_texture.keys().collect();
        indices.sort();
        for index in indices {
            println!("INDEX {index} -> {:?}", harvest.index_texture.get(index));
        }
        let mut draws: Vec<&String> = harvest.draws.keys().collect();
        draws.sort();
        for index in draws {
            let ranges = harvest.draws.get(index).cloned().unwrap_or_default();
            println!(
                "DRAWS {index} owner={:?} ranges={} textures={:?}",
                harvest.position_for_index(index),
                ranges.len(),
                ranges
                    .iter()
                    .map(|range| range.texture.clone())
                    .collect::<Vec<_>>()
            );
        }
        let maps: Vec<String> = harvest.textures.keys().cloned().collect();
        println!("TEXTURES by section: {} entries", maps.len());
        for (key, value) in &harvest.textures {
            if key.contains("身体") || key.contains("腿") {
                println!("TEXTURE {key} -> {value}");
            }
        }
    }

    /// Maintenance sweep over an installed library:
    /// `Eous_SWEEP_DIR=<Mods folder> cargo test --lib sweep_installed_mods -- --ignored --nocapture`
    #[test]
    #[ignore = "manual: needs Eous_SWEEP_DIR pointing at a Mods folder"]
    fn sweep_installed_mods() {
        let Some(root) = std::env::var_os("Eous_SWEEP_DIR").map(PathBuf::from) else {
            return;
        };

        let mut folders: Vec<String> = fs::read_dir(&root)
            .expect("read the sweep folder")
            .flatten()
            .filter(|entry| entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false))
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .filter(|name| !name.starts_with('.'))
            .collect();
        folders.sort();
        if let Some(only) = std::env::var_os("Eous_SWEEP_ONLY") {
            let only = only.to_string_lossy().to_string();
            folders.retain(|folder| folder == &only);
        }

        // `Eous_SWEEP_TOGGLE=variant=1` renders each folder under the given
        // toggle values; separate several with `;` (`body=0;dresstransparency=1`).
        let override_values: Option<Vec<PreviewToggleValue>> =
            std::env::var("Eous_SWEEP_TOGGLE").ok().map(|raw| {
                raw.split(';')
                    .filter_map(|entry| {
                        let (name, value) = entry.split_once('=')?;
                        Some(PreviewToggleValue {
                            name: name.trim().to_string(),
                            value: value.trim().to_string(),
                        })
                    })
                    .collect::<Vec<_>>()
            });

        for folder in folders {
            let started = std::time::Instant::now();
            let overrides = override_values.clone().filter(|values| !values.is_empty());
            match build_preview(&root, &folder, overrides, true) {
                Ok(preview) => eprintln!(
                    "OK   {folder} | parts={} | tex={} | warn={:?} | toggles={} | {}ms | mesh={}B | parts={:?} | toggles={:?}",
                    preview.parts.len(),
                    preview
                        .parts
                        .iter()
                        .filter(|part| part.texture.is_some())
                        .count(),
                    preview.warnings,
                    preview.toggles.len(),
                    started.elapsed().as_millis(),
                    // What the geometry costs on the wire: base64 of the
                    // encoded streams, which is what the IPC bridge carries.
                    preview
                        .parts
                        .iter()
                        .map(|part| part.positions.len()
                            + part.normals.len()
                            + part.uvs.len()
                            + part.indices.len())
                        .sum::<usize>(),
                    preview
                        .parts
                        .iter()
                        .map(|part| format!(
                            "{} v{} t{} far={:.0}% tex={:?}{}",
                            part.name,
                            part.vertex_count,
                            part.triangle_count,
                            far_edge_percent(part),
                            part.texture,
                            part.opacity
                                .map(|alpha| format!(" alpha={alpha:.2}"))
                                .unwrap_or_default()
                        ))
                        .collect::<Vec<_>>(),
                    preview
                        .toggles
                        .iter()
                        .map(|toggle| toggle.name.clone())
                        .collect::<Vec<_>>(),
                ),
                Err(error) => eprintln!(
                    "FAIL {folder} | {} | {}ms",
                    error,
                    started.elapsed().as_millis()
                ),
            }
        }
    }

    /// Decode a part and report the share of triangles that span the whole
    /// mesh — the library sweep's pairing check.
    fn far_edge_percent(part: &crate::mesh_loader::model::MeshPart) -> f32 {
        use crate::mesh_loader::optimize::IndexFormat;
        use meshopt::{decode_index_buffer, decode_index_sequence, decode_vertex_buffer};

        let Ok(positions) =
            decode_vertex_buffer::<[f32; 3]>(&part.positions, part.vertex_count as usize)
        else {
            return 0.0;
        };
        let indices: Vec<u32> = match part.index_format {
            IndexFormat::U16 => {
                decode_index_buffer::<u16>(&part.indices, part.triangle_count as usize * 3)
                    .map(|indices| indices.into_iter().map(u32::from).collect())
                    .unwrap_or_default()
            }
            IndexFormat::U32 => {
                decode_index_sequence::<u32>(&part.indices, part.triangle_count as usize * 3)
                    .unwrap_or_default()
            }
        };

        decode::far_edge_share(&positions, &indices) * 100.0
    }

    #[test]
    fn a_commented_draw_in_a_skipped_group_contributes_no_part() {
        // S11Mod's real shape, reproduced: one 18,932-vertex position buffer cut
        // into three disjoint index buffers (0..15603 / 15604..18897 /
        // 18898..18931 = 15,604 + 3,294 + 34 vertices), the first replaced with
        // a live `drawindexed = 70221` (of the 69,273-index dump) and the other
        // two commented out. All four overrides share `hash = abc`, and the
        // `...IB` section sets `handling = skip`, so the game submits BodyA
        // only - BodyB is the bag (hip-height island) the owner does not see
        // and BodyC is the visor. The preview used to draw B and C as whole
        // buffers, painting the bag back in. BodyC uses a `#` comment on
        // purpose: both comment prefixes must disable the draw.
        let scratch = Scratch::new("S11Shape");
        scratch.write_text(
            "S11Shape.ini",
            "[ResourceBodyPosition]\nfilename = BodyPosition.buf\nstride = 40\n\n\
             [ResourceBodyAIB]\nfilename = BodyA.ib\nformat = DXGI_FORMAT_R16_UINT\n\n\
             [ResourceBodyBIB]\nfilename = BodyB.ib\nformat = DXGI_FORMAT_R16_UINT\n\n\
             [ResourceBodyCIB]\nfilename = BodyC.ib\nformat = DXGI_FORMAT_R16_UINT\n\n\
             [TextureOverrideBody]\nhash = abc\nhandling = skip\n\n\
             [TextureOverrideBodyA]\nhash = abc\nmatch_first_index = 0\nib = ResourceBodyAIB\ndrawindexed = 70221, 0, 0\n\n\
             [TextureOverrideBodyB]\nhash = abc\nmatch_first_index = 46062\nib = ResourceBodyBIB\n; drawindexed = 9123, 0, 0\n\n\
             [TextureOverrideBodyC]\nhash = abc\nmatch_first_index = 55185\nib = ResourceBodyCIB\n# drawindexed = 90, 0, 0\n",
        );

        // 18,932 vertices behind the one buffer, as in the dump.
        let mut positions = Vec::with_capacity(18_932 * 40);
        for index in 0..18_932usize {
            let x = (index % 256) as f32 * 0.01;
            let y = (index / 256) as f32 * 0.01;
            for value in [x, y, 0.5f32] {
                positions.extend_from_slice(&value.to_le_bytes());
            }
            positions.extend_from_slice(&[0u8; 28]);
        }
        scratch.write("BodyPosition.buf", &positions);

        // Indices that stay inside each submesh's own vertex range.
        let ring = |from: usize, count: usize, indices: usize| -> Vec<u8> {
            (0..indices)
                .flat_map(|slot| {
                    let vertex = from + (slot % count);
                    (vertex as u16).to_le_bytes()
                })
                .collect()
        };
        scratch.write("BodyA.ib", &ring(0, 15_604, 69_273));
        scratch.write("BodyB.ib", &ring(15_604, 3_294, 9_123));
        scratch.write("BodyC.ib", &ring(18_898, 34, 90));

        let preview = scratch.build().expect("preview");
        assert_eq!(preview.parts.len(), 1, "{:?}", preview.parts);
        assert_eq!(preview.parts[0].name, "BodyA", "{:?}", preview.parts);
        assert_eq!(preview.parts[0].triangle_count, 23_091, "{:?}", preview.parts);
        // The live draw still clamps to the dump's real index count.
        assert!(
            preview
                .warnings
                .iter()
                .any(|warning| warning.contains("rendered the 69273 that fit")),
            "{:?}",
            preview.warnings
        );
    }

    #[test]
    fn a_rebind_only_index_buffer_still_draws_the_whole_buffer() {
        // The other side of the rule: a section that only rebinds `ib` and
        // never writes a `drawindexed` line leaves the game's own draw in
        // place, so the whole buffer is the draw. This must keep rendering -
        // only a *skipped* hash group with nothing submitted means "the mod
        // removed this geometry".
        let scratch = Scratch::new("Rebind");
        scratch.write_text(
            "Rebind.ini",
            "[ResourcePropPosition]\nfilename = PropPosition.buf\nstride = 40\n\n\
             [ResourcePropIB]\nfilename = Prop.ib\nformat = DXGI_FORMAT_R16_UINT\n\n\
             [TextureOverridePropIB]\nib = ResourcePropIB\n",
        );
        scratch.write(
            "PropPosition.buf",
            &position_buf(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]),
        );
        scratch.write("Prop.ib", &u16_indices(&[0, 1, 2]));

        let preview = scratch.build().expect("preview");
        assert_eq!(preview.parts.len(), 1, "{:?}", preview.parts);
        assert_eq!(preview.parts[0].triangle_count, 1, "{:?}", preview.parts);
    }

    #[test]
    fn a_commented_draw_in_a_hash_that_is_not_skipped_keeps_the_whole_buffer() {
        // M1 regression guard: a commented replacement draw only removes
        // geometry when the mod also skips the original draw for that hash.
        // Without `handling = skip` the game still submits the draw, so the
        // whole buffer must keep rendering.
        let scratch = Scratch::new("NotSkipped");
        scratch.write_text(
            "NotSkipped.ini",
            "[ResourcePropPosition]\nfilename = PropPosition.buf\nstride = 40\n\n\
             [ResourcePropAIB]\nfilename = PropA.ib\nformat = DXGI_FORMAT_R16_UINT\n\n\
             [ResourcePropBIB]\nfilename = PropB.ib\nformat = DXGI_FORMAT_R16_UINT\n\n\
             [TextureOverridePropA]\nhash = abc\nib = ResourcePropAIB\ndrawindexed = 3, 0, 0\n\n\
             [TextureOverridePropB]\nhash = abc\nib = ResourcePropBIB\n; drawindexed = 3, 0, 0\n",
        );
        scratch.write(
            "PropPosition.buf",
            &position_buf(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]),
        );
        scratch.write("PropA.ib", &u16_indices(&[0, 1, 2]));
        scratch.write("PropB.ib", &u16_indices(&[0, 1, 2]));

        let preview = scratch.build().expect("preview");
        assert_eq!(preview.parts.len(), 2, "{:?}", preview.parts);
        let total: u32 = preview.parts.iter().map(|part| part.triangle_count).sum();
        assert_eq!(total, 2, "{:?}", preview.parts);
    }

    #[test]
    fn a_skipped_hash_without_a_commented_draw_keeps_the_whole_buffer() {
        // Fail-open when the mod skips the hash but never comments out a draw:
        // the omission only fires on the explicit "this draw is off" evidence.
        let scratch = Scratch::new("SkippedNoComment");
        scratch.write_text(
            "SkippedNoComment.ini",
            "[ResourcePropPosition]\nfilename = PropPosition.buf\nstride = 40\n\n\
             [ResourcePropAIB]\nfilename = PropA.ib\nformat = DXGI_FORMAT_R16_UINT\n\n\
             [TextureOverridePropIB]\nhash = abc\nhandling = skip\n\n\
             [TextureOverridePropA]\nhash = abc\nib = ResourcePropAIB\n",
        );
        scratch.write(
            "PropPosition.buf",
            &position_buf(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]),
        );
        scratch.write("PropA.ib", &u16_indices(&[0, 1, 2]));

        let preview = scratch.build().expect("preview");
        assert_eq!(preview.parts.len(), 1, "{:?}", preview.parts);
        assert_eq!(preview.parts[0].triangle_count, 1, "{:?}", preview.parts);
    }

    #[test]
    fn a_commented_draw_in_a_group_with_drawindexed_auto_keeps_the_whole_buffer() {
        // Nekomata/Astra/Nicole shape: `handling = skip` + `drawindexed = auto`
        // in the `...IB` section replaces the original draw with the whole
        // bound buffer, and a sibling section binds the mod's IB (and may carry
        // a commented draw of its own). The group does submit geometry, so the
        // part must survive the skip rule.
        let scratch = Scratch::new("AutoDraw");
        scratch.write_text(
            "AutoDraw.ini",
            "[ResourceHairPosition]\nfilename = HairPosition.buf\nstride = 40\n\n\
             [ResourceHairAIB]\nfilename = HairA.ib\nformat = DXGI_FORMAT_R16_UINT\n\n\
             [TextureOverrideHairIB]\nhash = abc\nhandling = skip\ndrawindexed = auto\n\n\
             [TextureOverrideHairA]\nhash = abc\nmatch_first_index = 0\nib = ResourceHairAIB\n; drawindexed = 3, 0, 0\n",
        );
        scratch.write(
            "HairPosition.buf",
            &position_buf(&[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]),
        );
        scratch.write("HairA.ib", &u16_indices(&[0, 1, 2]));

        let preview = scratch.build().expect("preview");
        assert_eq!(preview.parts.len(), 1, "{:?}", preview.parts);
        assert_eq!(preview.parts[0].triangle_count, 1, "{:?}", preview.parts);
    }

    #[test]
    fn a_slice_with_no_binding_does_not_inherit_a_siblings_atlas() {
        // S11 shape: the body IB binds the mod's atlas, the bag IB (a separate
        // slice, its own match_first_index) binds none. `component_core`
        // collapses A/B as variants of one component, so the bag used to be
        // painted with the body sheet - it looked like skin and suit fabric.
        let scratch = Scratch::new("Slices");
        scratch.write_text(
            "Slices.ini",
            "[ResourceBodyPosition]\nfilename = BodyPosition.buf\nstride = 40\n\n\
             [ResourceBodyAIB]\nfilename = BodyA.ib\nformat = DXGI_FORMAT_R16_UINT\n\n\
             [ResourceBodyBIB]\nfilename = BodyB.ib\nformat = DXGI_FORMAT_R16_UINT\n\n\
             [ResourceBodyTexcoord]\nfilename = BodyTexcoord.buf\nstride = 20\n\n\
             [ResourceBodyADiffuse]\nfilename = BodyADiffuse.dds\n\n\
             [TextureOverrideBodyA]\nmatch_first_index = 0\nib = ResourceBodyAIB\n\
             vb1 = ResourceBodyTexcoord\n\
             Resource\\ZZMI\\Diffuse = ref ResourceBodyADiffuse\ndrawindexed = 3, 0, 0\n\n\
             [TextureOverrideBodyB]\nmatch_first_index = 3\nib = ResourceBodyBIB\n\
             vb1 = ResourceBodyTexcoord\n; drawindexed = 3, 0, 0\n",
        );
        scratch.write(
            "BodyPosition.buf",
            &position_buf(&[
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [0.0, 0.0, 1.0],
            ]),
        );
        let mut texcoord = Vec::new();
        for uv in [[0.0f32, 0.0f32], [0.5, 0.25], [1.0, 1.0], [0.25, 0.75]] {
            for value in uv {
                texcoord.extend_from_slice(&value.to_le_bytes());
            }
            texcoord.extend_from_slice(&[0u8; 12]);
        }
        scratch.write("BodyTexcoord.buf", &texcoord);
        scratch.write("BodyA.ib", &u16_indices(&[0, 1, 2]));
        scratch.write("BodyB.ib", &u16_indices(&[1, 2, 3]));
        scratch.write("BodyADiffuse.dds", &bgra_dds(&[[255, 0, 0, 255]; 4]));

        let preview = scratch.build().expect("preview");
        assert_eq!(preview.parts.len(), 2, "{:?}", preview.parts);

        let body = preview
            .parts
            .iter()
            .find(|part| part.name.starts_with("BodyA"))
            .expect("body part");
        assert!(body.texture.is_some(), "the bound slice keeps its atlas");

        let bag = preview
            .parts
            .iter()
            .find(|part| part.name.starts_with("BodyB"))
            .expect("unbound slice");
        assert!(
            bag.texture.is_none(),
            "the unbound slice must not borrow the body sheet"
        );
        assert!(preview
            .warnings
            .iter()
            .any(|warning| warning.contains("no diffuse texture is shipped")));
    }

    #[test]
    fn ignores_manager_backups_that_would_duplicate_geometry() {
        let scratch = basic_mod();
        // Same INI under a backup name: stacking it would render the triangle
        // twice with stale resource paths.
        scratch.write_text("DISABLED_MyProp.ini", BASIC_INI);
        scratch.write_text("MyProp.ini.bak", BASIC_INI);

        let preview = scratch.build().expect("preview");
        assert_eq!(preview.parts.len(), 1);
        assert_eq!(preview.parts[0].triangle_count, 1);
    }
}

#[cfg(test)]
mod texture_tests {
    use super::*;

    fn parsed_ini(text: &str) -> ParsedIni {
        (
            "body.ini".to_string(),
            PathBuf::from("body.ini"),
            parser::split_lines(text),
        )
    }

    /// State seeded from `[Constants]` exactly as `build_preview` does.
    fn base_state(parsed: &[ParsedIni]) -> ToggleState {
        let mut state = ToggleState::default();
        for (_, _, lines) in parsed {
            variants::collect_defaults(lines, &mut state);
        }
        state
    }

    #[test]
    fn exposes_only_toggles_that_change_the_model() {
        let parsed = vec![parsed_ini(
            "[Constants]\r\n\
             global persist $hide_hat = 0\r\n\
             global persist $unused = 0\r\n\
             [KeyHideHat]\r\n\
             key = VK_1\r\n\
             type = cycle\r\n\
             $hide_hat = 0, 1\r\n\
             [TextureOverrideHat]\r\n\
             if $hide_hat == 0\r\n\
             \tvb0 = ResourceHatPosition\r\n\
             \tib = ResourceHatIB\r\n\
             \tdrawindexed = 3, 0, 0\r\n\
             else\r\n\
             \tvb0 = ResourceHatHidden\r\n\
             \tib = ResourceHatHiddenIB\r\n\
             \tdrawindexed = 3, 0, 0\r\n\
             endif\r\n\
             if $unused == 1\r\n\
             \t; the branch has no binding, so the toggle changes nothing\r\n\
             endif\r\n",
        )];
        let state = base_state(&parsed);
        let harvest = harvest_all(&parsed, &state);

        let toggles = supported_toggles(&parsed, &state, &harvest);
        assert_eq!(toggles.len(), 1, "{toggles:?}");
        let toggle = &toggles[0];
        assert_eq!(toggle.name, "hide_hat");
        assert_eq!(toggle.label, "Hide hat");
        assert_eq!(toggle.value, "0");
        assert_eq!(toggle.options, vec!["0".to_string(), "1".to_string()]);
    }

    #[test]
    fn exposes_a_model_changing_key_bound_toggle() {
        // A `[Key*]` cycle that only moves a draw range still changes the
        // submitted triangles: the model-output predicate must keep exposing it.
        let parsed = vec![parsed_ini(
            "[Constants]\r\n\
             global persist $shoes = 0\r\n\
             [KeyShoes]\r\n\
             key = VK_1\r\n\
             type = cycle\r\n\
             $shoes = 0, 1\r\n\
             [TextureOverrideShoes]\r\n\
             if $shoes == 1\r\n\
             \tib = ResourceShoesIB\r\n\
             \tdrawindexed = 6, 6, 0\r\n\
             else\r\n\
             \tib = ResourceNoShoesIB\r\n\
             \tdrawindexed = 6, 0, 0\r\n\
             endif\r\n",
        )];
        let state = base_state(&parsed);
        let harvest = harvest_all(&parsed, &state);

        let toggles = supported_toggles(&parsed, &state, &harvest);
        assert_eq!(toggles.len(), 1, "{toggles:?}");
        assert_eq!(toggles[0].name, "shoes");
        assert_eq!(toggles[0].value, "0");
        assert_eq!(toggles[0].options, vec!["0".to_string(), "1".to_string()]);
    }

    /// Sunbringer Eldreda shape, all three detection paths at once: a
    /// drawindexed-gated toggle and a `handling = skip`-only toggle over a
    /// mod-bound IB change the rendered model and must be offered; a
    /// texture-only cape toggle over the game's own draw (no IB/VB bound,
    /// its `.buf` files ship empty) renders no part either way and must
    /// not appear.
    #[test]
    fn detects_skip_only_toggles_but_not_texture_only_cape_toggles() {
        let parsed = vec![parsed_ini(
            "[Constants]\r\n\
             global $hide_top = 0\r\n\
             global $hide_cape = 0\r\n\
             global $hide_veil = 0\r\n\
             [KeyToggleTop]\r\n\
             key = 5\r\n\
             type = toggle\r\n\
             $hide_top = 1\r\n\
             [KeyToggleCape]\r\n\
             key = 8\r\n\
             type = toggle\r\n\
             $hide_cape = 1\r\n\
             [KeyToggleVeil]\r\n\
             key = 9\r\n\
             type = toggle\r\n\
             $hide_veil = 1\r\n\
             [TextureOverrideBody]\r\n\
             hash = aaaa0001\r\n\
             ib = ResourceBodyIB\r\n\
             if $hide_top == 0\r\n\
             \tdrawindexed = 3, 0, 0\r\n\
             endif\r\n\
             [TextureOverrideCape]\r\n\
             hash = bbbb0002\r\n\
             match_first_index = 0\r\n\
             match_index_count = 3\r\n\
             Resource\\ZZMI\\Diffuse = ref ResourceCapeDiffuse\r\n\
             if $hide_cape == 1\r\n\
             \thandling = skip\r\n\
             endif\r\n\
             [TextureOverrideVeil]\r\n\
             hash = cccc0003\r\n\
             ib = ResourceVeilIB\r\n\
             if $hide_veil == 1\r\n\
             \thandling = skip\r\n\
             endif\r\n",
        )];
        let state = base_state(&parsed);
        let harvest = harvest_all(&parsed, &state);

        let toggles = supported_toggles(&parsed, &state, &harvest);
        let names: Vec<&str> = toggles.iter().map(|toggle| toggle.name.as_str()).collect();
        assert_eq!(names, vec!["hide_top", "hide_veil"], "{toggles:?}");
    }

    #[test]
    fn a_non_persist_toggle_is_marked_persist_and_saved_for_the_game() {
        // Sunbringer Eldreda shape: `global $veil = 0` without `persist` is
        // re-initialized by the loader on every start, so a `d3dx_user.ini`
        // entry for it was ignored by the game and saving changed the preview
        // only. Saving now adds `persist` to the mod's own declaration (with a
        // `.bak` copy) before writing the value, so the game restores it.
        let mods = std::env::temp_dir().join(format!("zzmm-nonpersist-{}", std::process::id()));
        let root = mods.join("SaveMod");
        let _ = std::fs::remove_dir_all(&mods);
        fs::create_dir_all(&root).expect("mod dir");
        fs::write(
            root.join("SaveMod.ini"),
            "; header\r\n[Constants]\r\n\
             global persist $hat = 0\r\n\
             global $veil = 0 ; hide veil\r\n\
             \r\n\
             [TextureOverrideBody]\r\n\
             if $veil == 1\r\n\
             \tvb0 = ResourceVeilOn\r\n\
             endif\r\n",
        )
        .expect("ini");
        fs::write(mods.join("d3dx_user.ini"), "[Constants]\r\n").expect("user ini");

        let saved = write_preview_toggles(
            &mods,
            &mods.join("config"),
            "SaveMod",
            &[
                PreviewToggleValue {
                    name: "hat".to_string(),
                    value: "1".to_string(),
                },
                PreviewToggleValue {
                    name: "veil".to_string(),
                    value: "1".to_string(),
                },
            ],
        )
        .expect("saved");

        assert!(saved.missing.is_empty(), "{saved:?}");
        assert_eq!(saved.written.len(), 2, "{saved:?}");
        let ini = fs::read_to_string(root.join("SaveMod.ini")).expect("read ini");
        assert!(ini.contains("global persist $veil = 0 ; hide veil"), "{ini}");
        assert!(!ini.contains("global $veil"), "{ini}");
        assert!(root.join("SaveMod.ini.bak").is_file(), "INI edit keeps a backup");
        let content = fs::read_to_string(mods.join("d3dx_user.ini")).expect("read");
        assert!(
            content.contains("$\\mods\\savemod\\savemod.ini\\hat = 1"),
            "{content}"
        );
        assert!(
            content.contains("$\\mods\\savemod\\savemod.ini\\veil = 1"),
            "{content}"
        );

        // Saving a second value from the same INI does not add `persist` twice.
        write_preview_toggles(
            &mods,
            &mods.join("config"),
            "SaveMod",
            &[PreviewToggleValue {
                name: "veil".to_string(),
                value: "0".to_string(),
            }],
        )
        .expect("saved again");
        let ini = fs::read_to_string(root.join("SaveMod.ini")).expect("read ini");
        assert_eq!(
            ini.matches("persist").count(),
            ini.matches("global persist").count(),
            "{ini}"
        );
        assert!(ini.contains("global persist $veil = 0"), "{ini}");
        let content = fs::read_to_string(mods.join("d3dx_user.ini")).expect("read");
        assert!(
            content.contains("$\\mods\\savemod\\savemod.ini\\veil = 0"),
            "{content}"
        );

        let _ = std::fs::remove_dir_all(&mods);
    }

    #[test]
    fn excludes_model_changing_internal_condition_flags() {
        // BelleStars_Toggles shape: `$bear` and `$starshairdraw` are
        // [Constants]/condition flags that switch geometry, but no [Key*]
        // section binds them, so the viewer must not offer them as in-game
        // controls. `$noop` is key-bound yet changes nothing, proving the
        // model-output predicate still filters candidates after the new gate.
        let parsed = vec![parsed_ini(
            "[Constants]\r\n\
             global persist $bear = 0\r\n\
             global persist $starshairdraw = 1\r\n\
             global persist $noop = 0\r\n\
             [KeyNoop]\r\n\
             key = VK_2\r\n\
             type = cycle\r\n\
             $noop = 0, 1\r\n\
             [TextureOverrideBear]\r\n\
             if $bear == 1\r\n\
             \tvb0 = ResourceBearPosition\r\n\
             else\r\n\
             \tvb0 = ResourceBodyPosition\r\n\
             endif\r\n\
             [TextureOverrideHair]\r\n\
             if $starshairdraw == 1\r\n\
             \tvb0 = ResourceStarHairPosition\r\n\
             endif\r\n\
             if $noop == 1\r\n\
             \t; no binding: the key-bound variable changes nothing\r\n\
             endif\r\n",
        )];
        let state = base_state(&parsed);
        let harvest = harvest_all(&parsed, &state);

        let toggles = supported_toggles(&parsed, &state, &harvest);
        assert!(toggles.is_empty(), "{toggles:?}");
    }

    #[test]
    fn a_menu_toggled_item_flag_is_a_control_without_a_key_section() {
        // Sunna/Yuzuha shape: the slot menu flips the item flags itself
        // (`$jacket = 1 - $jacket`), so no `[Key*]` section ever binds them,
        // yet they are exactly what the user toggles in game.
        let parsed = vec![parsed_ini(
            "[Constants]\r\n\
             global persist $jacket = 1\r\n\
             [CommandListClickedSlot]\r\n\
             $jacket = 1 - $jacket\r\n\
             [Present]\r\n\
             run = CommandListClickedSlot\r\n\
             [TextureOverrideJacket]\r\n\
             if $jacket == 1\r\n\
             \tvb0 = ResourceJacketOn\r\n\
             else\r\n\
             \tvb0 = ResourceJacketOff\r\n\
             endif\r\n",
        )];
        let state = base_state(&parsed);
        let harvest = harvest_all(&parsed, &state);

        let toggles = supported_toggles(&parsed, &state, &harvest);
        assert_eq!(toggles.len(), 1, "{toggles:?}");
        let toggle = &toggles[0];
        assert_eq!(toggle.name, "jacket");
        assert_eq!(toggle.label, "Jacket");
        assert_eq!(toggle.value, "1");
        assert_eq!(toggle.options, vec!["0".to_string(), "1".to_string()]);
    }

    #[test]
    fn a_flag_the_mod_derives_itself_is_not_a_control() {
        // BelleStars shape: the mod writes `$bear` from game state every frame
        // and never from itself, so the user cannot toggle it in game.
        let parsed = vec![parsed_ini(
            "[Constants]\r\n\
             global $bear = 0\r\n\
             [Present]\r\n\
             post $bear = 0\r\n\
             [CommandListSetBear]\r\n\
             $bear = 1\r\n\
             [TextureOverrideBear]\r\n\
             if $bear == 1\r\n\
             \tvb0 = ResourceBearPosition\r\n\
             else\r\n\
             \tvb0 = ResourceBodyPosition\r\n\
             endif\r\n",
        )];
        let state = base_state(&parsed);
        let harvest = harvest_all(&parsed, &state);

        let toggles = supported_toggles(&parsed, &state, &harvest);
        assert!(toggles.is_empty(), "{toggles:?}");
    }

    #[test]
    fn a_menu_only_toggle_is_not_a_control() {
        // The slot menu rebinds `ps-t100` on its own art, without a draw, and
        // the item flags it flips still have to earn their place: a flag that
        // only switches menu art must not appear next to a body part toggle.
        let parsed = vec![parsed_ini(
            "[Constants]\r\n\
             global persist $oiled = 0\r\n\
             global persist $jacket = 1\r\n\
             [CommandListClickedSlot]\r\n\
             $oiled = 1 - $oiled\r\n\
             $jacket = 1 - $jacket\r\n\
             [CommandListSlotItemImage]\r\n\
             if $oiled == 0\r\n\
             \tps-t100 = ResourceMenuItem.1\r\n\
             else\r\n\
             \tps-t100 = ResourceMenuItem.1Hover\r\n\
             endif\r\n\
             [TextureOverrideJacket]\r\n\
             if $jacket == 1\r\n\
             \tvb0 = ResourceJacketOn\r\n\
             \tib = ResourceJacketOnIB\r\n\
             \tdrawindexed = 3, 0, 0\r\n\
             else\r\n\
             \tvb0 = ResourceJacketOff\r\n\
             \tib = ResourceJacketOffIB\r\n\
             \tdrawindexed = 3, 0, 0\r\n\
             endif\r\n",
        )];
        let state = base_state(&parsed);
        let harvest = harvest_all(&parsed, &state);

        let toggles = supported_toggles(&parsed, &state, &harvest);
        let names: Vec<&str> = toggles.iter().map(|toggle| toggle.name.as_str()).collect();
        assert_eq!(names, vec!["jacket"], "{toggles:?}");
    }

    #[test]
    fn an_override_flips_the_variant_the_preview_draws() {
        let parsed = vec![parsed_ini(
            "[Constants]\r\n\
             global persist $hide_hat = 0\r\n\
             [TextureOverrideHat]\r\n\
             if $hide_hat == 0\r\n\
             \tvb0 = ResourceHatOn\r\n\
             else\r\n\
             \tvb0 = ResourceHatOff\r\n\
             endif\r\n",
        )];
        let mut state = base_state(&parsed);
        let gate: BTreeSet<String> = ["hide_hat".to_string()].into_iter().collect();

        apply_overrides(
            &mut state,
            &[PreviewToggleValue {
                name: "Hide_Hat".to_string(),
                value: "1".to_string(),
            }],
            &gate,
        );
        assert_eq!(state.value("hide_hat"), Some("1"));

        // A name the mod does not gate on is ignored instead of mutating state.
        apply_overrides(
            &mut state,
            &[PreviewToggleValue {
                name: "draw_type".to_string(),
                value: "0".to_string(),
            }],
            &gate,
        );
        assert_eq!(state.value("draw_type"), None);

        // A non-numeric value cannot be one of the viewer's numeric options.
        apply_overrides(
            &mut state,
            &[PreviewToggleValue {
                name: "hide_hat".to_string(),
                value: "on".to_string(),
            }],
            &gate,
        );
        assert_eq!(state.value("hide_hat"), Some("1"));

        let harvest = harvest_all(&parsed, &state);
        assert!(harvest.active.contains("resourcehatoff"));
        assert!(harvest.hides("ResourceHatOn"));
    }

    #[test]
    fn cycle_toggle_keeps_its_constants_default_and_sorts_numerically() {
        // The exact reproduction from the paired-branch review: a cycle writes
        // only its on-values, while the [Constants] default is the off state.
        let parsed = vec![parsed_ini(
            "[Constants]\r\n\
             global persist $swapkey = 0\r\n\
             [KeyCycle]\r\n\
             key = VK_3\r\n\
             type = cycle\r\n\
             $swapkey = 2, 10\r\n\
             [TextureOverrideBody]\r\n\
             if $swapkey == 2\r\n\
             \tvb0 = ResourceBody2\r\n\
             else if $swapkey == 10\r\n\
             \tvb0 = ResourceBody10\r\n\
             else\r\n\
             \tvb0 = ResourceBody0\r\n\
             endif\r\n",
        )];
        let state = base_state(&parsed);
        let harvest = harvest_all(&parsed, &state);

        let toggles = supported_toggles(&parsed, &state, &harvest);
        assert_eq!(toggles.len(), 1, "{toggles:?}");
        let toggle = &toggles[0];
        assert_eq!(toggle.name, "swapkey");
        assert_eq!(toggle.value, "0");
        assert_eq!(
            toggle.options,
            vec!["0".to_string(), "2".to_string(), "10".to_string()]
        );
        assert!(
            toggle.options.contains(&toggle.value),
            "currentValue must be one of options"
        );
    }

    #[test]
    fn present_derived_selector_is_exposed() {
        let parsed = vec![parsed_ini(
            "[Constants]\r\n\
             global persist $outfit = 0\r\n\
             global persist $outfit_on = 0\r\n\
             [KeyOutfit]\r\n\
             key = VK_1\r\n\
             type = cycle\r\n\
             $outfit = 0, 1\r\n\
             [Present]\r\n\
             if $outfit == 1\r\n\
             \t$outfit_on = 1\r\n\
             else\r\n\
             \t$outfit_on = 0\r\n\
             endif\r\n\
             [TextureOverrideBody]\r\n\
             hash = abc\r\n\
             if $outfit_on == 1\r\n\
             \tvb0 = ResourceOutfit1\r\n\
             else\r\n\
             \tvb0 = ResourceOutfit0\r\n\
             endif\r\n",
        )];
        let mut state = base_state(&parsed);
        // `$outfit_on` is only derived by `[Present]`, exactly as in the build.
        for (_, _, lines) in &parsed {
            variants::apply_present_assignments(lines, &mut state);
        }
        assert_eq!(state.value("outfit_on"), Some("0"));
        let harvest = harvest_all(&parsed, &state);
        assert!(harvest.active.contains("resourceoutfit0"));

        let toggles = supported_toggles(&parsed, &state, &harvest);
        let outfit = toggles
            .iter()
            .find(|toggle| toggle.name == "outfit")
            .expect("Present-mediated selector must be exposed");
        assert_eq!(outfit.value, "0");
        assert_eq!(outfit.options, vec!["0".to_string(), "1".to_string()]);
    }

    #[test]
    fn completed_boolean_pair_makes_a_single_branch_toggle_exposed() {
        // Only `0` is written: the `else` branch is the implicit `1`.
        let parsed = vec![parsed_ini(
            "[Constants]\r\n\
             global persist $show_weapon = 0\r\n\
             [KeyShowWeapon]\r\n\
             key = VK_1\r\n\
             type = toggle\r\n\
             $show_weapon = 0\r\n\
             [TextureOverrideWeapon]\r\n\
             if $show_weapon == 0\r\n\
             \tvb0 = ResourceWeaponHidden\r\n\
             else\r\n\
             \tvb0 = ResourceWeaponShown\r\n\
             endif\r\n",
        )];
        let state = base_state(&parsed);
        let harvest = harvest_all(&parsed, &state);

        let toggles = supported_toggles(&parsed, &state, &harvest);
        assert_eq!(toggles.len(), 1);
        assert_eq!(toggles[0].options, vec!["0".to_string(), "1".to_string()]);
    }

    #[test]
    fn probing_controls_preserves_other_present_overridden_toggles() {
        let parsed = vec![parsed_ini(
            "[Constants]\r\n\
             global persist $outfit = 0\r\n\
             global $outfit_live = 0\r\n\
             global $ui_cursor = -1\r\n\
             [Present]\r\n\
             $outfit_live = $outfit\r\n\
             [CommandListMenu]\r\n\
             if $ui_cursor >= 100 && $ui_cursor <= 200\r\n\
             \t$ui_cursor = $ui_cursor - 10\r\n\
             endif\r\n\
             [TextureOverrideBody]\r\n\
             hash = abc\r\n\
             vb0 = ResourceBodyPos\r\n\
             ib = ResourceBodyIB\r\n\
             if $outfit_live == 1\r\n\
             \tdrawindexed = 60, 0, 0\r\n\
             else\r\n\
             \tdrawindexed = 30, 0, 0\r\n\
             endif\r\n",
        )];
        let mut state = base_state(&parsed);
        let overrides = vec![PreviewToggleValue {
            name: "outfit_live".to_string(),
            value: "1".to_string(),
        }];
        let mut gate = BTreeSet::new();
        gate.insert("outfit_live".to_string());
        gate.insert("outfit".to_string());
        apply_overrides(&mut state, &overrides, &gate);
        for (_, _, lines) in &parsed {
            variants::apply_present_assignments(lines, &mut state);
        }
        apply_overrides(&mut state, &overrides, &gate);

        let harvest = harvest_all(&parsed, &state);
        let slices: Vec<&[crate::ini_parser::parser::IniLine]> =
            parsed.iter().map(|(_, _, l)| l.as_slice()).collect();
        let source = variants::prepare_many(&slices);
        let toggles = supported_toggles_with_source(
            &parsed,
            &source,
            &state,
            &state,
            &overrides,
            &harvest,
            None,
            None,
        );

        assert!(
            !toggles.iter().any(|t| t.name == "ui_cursor"),
            "active overrides must stay intact when probing unrelated UI variables: {toggles:?}"
        );
    }


    #[test]
    fn build_preview_honours_a_toggle_override() {
        let mods = std::env::temp_dir().join(format!(
            "zzmm-toggle-preview-{}",
            std::process::id()
        ));
        let root = mods.join("ToggleWeaponMod");
        let _ = std::fs::remove_dir_all(&mods);
        std::fs::create_dir_all(&root).expect("temp mod dir");

        let vertex_buffer = |vertices: usize| {
            let mut bytes = Vec::with_capacity(vertices * 40);
            for index in 0..vertices {
                let base = index as f32 * 0.1;
                for value in [base, 0.0, base] {
                    bytes.extend_from_slice(&value.to_le_bytes());
                }
                bytes.extend_from_slice(&[0u8; 28]);
            }
            bytes
        };
        let index_buffer = |indices: &[u16]| -> Vec<u8> {
            indices.iter().flat_map(|index| index.to_le_bytes()).collect()
        };

        std::fs::write(root.join("WeaponOffPosition.buf"), vertex_buffer(4)).expect("off vb");
        std::fs::write(root.join("WeaponOnPosition.buf"), vertex_buffer(8)).expect("on vb");
        std::fs::write(root.join("WeaponOff.ib"), index_buffer(&[0, 1, 2, 1, 2, 3]))
            .expect("off ib");
        std::fs::write(root.join("WeaponOn.ib"), index_buffer(&[0, 1, 2, 3, 4, 5]))
            .expect("on ib");
        std::fs::write(
            root.join("weapon.ini"),
            "[Constants]\r\n\
             global persist $show_weapon = 0\r\n\
             \r\n\
             [KeyShowWeapon]\r\n\
             key = VK_1\r\n\
             type = cycle\r\n\
             $show_weapon = 0, 1\r\n\
             \r\n\
             [ResourceWeaponOffPosition]\r\n\
             filename = WeaponOffPosition.buf\r\n\
             stride = 40\r\n\
             \r\n\
             [ResourceWeaponOnPosition]\r\n\
             filename = WeaponOnPosition.buf\r\n\
             stride = 40\r\n\
             \r\n\
             [ResourceWeaponOffIB]\r\n\
             filename = WeaponOff.ib\r\n\
             format = DXGI_FORMAT_R16_UINT\r\n\
             \r\n\
             [ResourceWeaponOnIB]\r\n\
             filename = WeaponOn.ib\r\n\
             format = DXGI_FORMAT_R16_UINT\r\n\
             \r\n\
             [TextureOverrideWeapon]\r\n\
             hash = abc\r\n\
             if $show_weapon == 0\r\n\
             \tvb0 = ResourceWeaponOffPosition\r\n\
             \tib = ResourceWeaponOffIB\r\n\
             \tdrawindexed = 6, 0, 0\r\n\
             else\r\n\
             \tvb0 = ResourceWeaponOnPosition\r\n\
             \tib = ResourceWeaponOnIB\r\n\
             \tdrawindexed = 6, 0, 0\r\n\
             endif\r\n",
        )
        .expect("ini");

        let base = build_preview(&mods, "ToggleWeaponMod", None, true).expect("base preview");
        assert_eq!(base.toggles.len(), 1, "{:?}", base.toggles);
        assert_eq!(base.toggles[0].name, "show_weapon");
        assert_eq!(base.toggles[0].value, "0");
        assert_eq!(base.parts.len(), 1);
        assert_eq!(base.parts[0].name, "WeaponOff");
        assert_eq!(base.parts[0].vertex_count, 4);

        let toggled = build_preview(
            &mods,
            "ToggleWeaponMod",
            Some(vec![PreviewToggleValue {
                name: "Show_Weapon".to_string(),
                value: "1".to_string(),
            }]),
            true,
        )
        .expect("override preview");
        assert_eq!(toggled.parts.len(), 1);
        assert_eq!(toggled.parts[0].name, "WeaponOn");
        // The buffer holds 8 vertices; the draw's six indices reference six of
        // them, and meshoptimizer's pass ships only what is drawn.
        assert_eq!(toggled.parts[0].vertex_count, 6);
        assert_eq!(toggled.parts[0].triangle_count, 2);
        assert_eq!(toggled.toggles[0].value, "1");
    }

    /// `Sunbringer Lindverne Bunny`'s shape, all three traps at once:
    ///
    /// * the body position is a buffer the mod's own compute shader fills
    ///   (`[ResourceBodyPosed]`, no file, written from `BodyPos_Lind.buf`), so
    ///   the draw binds something that cannot be decoded while its source can;
    /// * one section draws the head slice and then the body, binding two index
    ///   buffers in sequence under the same `match_first_index` — consecutive
    ///   slices, not alternatives of one draw;
    /// * the horns have their own position and index buffer, which the body's
    ///   fallback used to swallow and then draw against the wrong vertices (the
    ///   spikes the preview showed).
    #[test]
    fn renders_a_compute_filled_body_with_the_index_buffers_it_draws() {
        let mods = std::env::temp_dir().join(format!(
            "zzmm-compute-preview-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&mods);

        let vertices = |count: usize| -> Vec<u8> { vec![0u8; count * 40] };
        let indices = |values: &[u16]| -> Vec<u8> {
            let mut bytes = Vec::new();
            for value in values {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            bytes
        };

        let root = mods.join("ComputePosed");
        fs::create_dir_all(&root).expect("compute dir");
        fs::write(root.join("BodyPos_Lind.buf"), vertices(6)).expect("pos vb");
        fs::write(root.join("BodyIB.buf"), indices(&[0, 1, 2, 3, 4, 5])).expect("body ib");
        fs::write(root.join("HeadEarsIB.buf"), indices(&[0, 1, 2])).expect("head ib");
        fs::write(root.join("HornsPos.buf"), vertices(3)).expect("horns vb");
        fs::write(root.join("HornsIB.buf"), indices(&[0, 1, 2])).expect("horns ib");
        fs::write(
            root.join("body.ini"),
            "[TextureOverrideBodyPosition]\r\n\
             hash = 9d012702\r\n\
             run = CommandListCSPose\r\n\
             \r\n\
             [CommandListCSPose]\r\n\
             cs-t1 = copy ResourceBodyPosLind\r\n\
             cs-u0 = copy ResourceBodyPosed\r\n\
             run = CustomShaderCSPose\r\n\
             ResourceBodyPosed = copy cs-u0\r\n\
             \r\n\
             [TextureOverrideBodyA]\r\n\
             hash = c0975bbf\r\n\
             vb0 = ResourceBodyPosed\r\n\
             ib = ResourceHeadEarsIB\r\n\
             drawindexed = 3, 0, 0\r\n\
             ib = ResourceBodyIB\r\n\
             drawindexed = 3, 0, 0\r\n\
             drawindexed = 3, 3, 0\r\n\
             \r\n\
             [TextureOverrideHorns]\r\n\
             hash = 41a44a7a\r\n\
             vb0 = ResourceHornsPos\r\n\
             ib = ResourceHornsIB\r\n\
             drawindexed = 3, 0, 0\r\n\
             \r\n\
             [ResourceBodyPosed]\r\n\
             type = Buffer\r\n\
             stride = 40\r\n\
             array = 6\r\n\
             \r\n\
             [ResourceBodyPosLind]\r\n\
             type = Buffer\r\n\
             stride = 40\r\n\
             filename = BodyPos_Lind.buf\r\n\
             \r\n\
             [ResourceBodyIB]\r\n\
             type = Buffer\r\n\
             format = DXGI_FORMAT_R16_UINT\r\n\
             filename = BodyIB.buf\r\n\
             \r\n\
             [ResourceHeadEarsIB]\r\n\
             type = Buffer\r\n\
             format = DXGI_FORMAT_R16_UINT\r\n\
             filename = HeadEarsIB.buf\r\n\
             \r\n\
             [ResourceHornsPos]\r\n\
             type = Buffer\r\n\
             stride = 40\r\n\
             filename = HornsPos.buf\r\n\
             \r\n\
             [ResourceHornsIB]\r\n\
             type = Buffer\r\n\
             format = DXGI_FORMAT_R16_UINT\r\n\
             filename = HornsIB.buf\r\n",
        )
        .expect("compute ini");

        let preview = build_preview(&mods, "ComputePosed", None, true).expect("compute preview");
        let mut tris: Vec<u32> = preview
            .parts
            .iter()
            .map(|part| part.triangle_count)
            .collect();
        tris.sort_unstable();
        assert_eq!(preview.parts.len(), 3, "{:?}", preview.parts);
        assert_eq!(tris, [1, 1, 2], "head slice, horns, body");
        // The horns are drawn from their own position: the body's fallback must
        // not claim their index buffer and pair it with the body vertices.
        assert!(
            preview
                .parts
                .iter()
                .any(|part| part.name == "HornsPos" && part.triangle_count == 1),
            "{:?}",
            preview.parts
        );

        let _ = fs::remove_dir_all(&mods);
    }

    /// `Sunbringer Race Queen`'s shape: the body vertex buffer is drawn with
    /// index buffers named after the pieces (`SunbringerUpperIB`,
    /// `SunbringerLowerIB` — nothing says "body", and `vb0` is bound by a
    /// sibling override that shares the `hash`). The preview used to report no
    /// part at all; every bound index buffer now gets its own part.
    ///
    /// The abbreviated-name half of the same fix (`LindBunnyPos_Lind.buf`, the
    /// `Lindverne Bunny` shape) is pinned by `resources`' own unit test.
    #[test]
    fn renders_a_body_whose_index_buffers_are_named_after_its_pieces() {
        let mods = std::env::temp_dir().join(format!(
            "zzmm-versatile-preview-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&mods);

        let vertices = |count: usize| {
            let mut bytes = Vec::with_capacity(count * 40);
            for index in 0..count {
                let base = index as f32 * 0.1;
                for value in [base, 0.0, base] {
                    bytes.extend_from_slice(&value.to_le_bytes());
                }
                bytes.extend_from_slice(&[0u8; 28]);
            }
            bytes
        };
        let indices = |values: &[u16]| -> Vec<u8> {
            values.iter().flat_map(|index| index.to_le_bytes()).collect()
        };

        let pieces = mods.join("PieceIBs");
        fs::create_dir_all(&pieces).expect("piece dir");
        fs::write(pieces.join("BodyPosition.buf"), vertices(6)).expect("vb");
        fs::write(pieces.join("Upper.ib"), indices(&[0, 1, 2])).expect("upper ib");
        fs::write(pieces.join("Lower.ib"), indices(&[3, 4, 5])).expect("lower ib");
        fs::write(
            pieces.join("pieces.ini"),
            "[ResourceBodyPosition]\r\n\
             filename = BodyPosition.buf\r\n\
             stride = 40\r\n\
             \r\n\
             [ResourceUpperIB]\r\n\
             filename = Upper.ib\r\n\
             format = DXGI_FORMAT_R16_UINT\r\n\
             \r\n\
             [ResourceLowerIB]\r\n\
             filename = Lower.ib\r\n\
             format = DXGI_FORMAT_R16_UINT\r\n\
             \r\n\
             [TextureOverrideBodyBlend]\r\n\
             hash = abc\r\n\
             vb0 = ResourceBodyPosition\r\n\
             \r\n\
             [TextureOverrideBodyA]\r\n\
             hash = abc\r\n\
             ib = ResourceUpperIB\r\n\
             drawindexed = 3, 0, 0\r\n\
             ib = ResourceLowerIB\r\n\
             drawindexed = 3, 0, 0\r\n",
        )
        .expect("pieces ini");

        let preview = build_preview(&mods, "PieceIBs", None, true).expect("piece preview");
        assert_eq!(
            preview.parts.len(),
            2,
            "one part per bound index buffer: {:?}",
            preview
                .parts
                .iter()
                .map(|part| part.name.clone())
                .collect::<Vec<_>>()
        );

        let _ = fs::remove_dir_all(&mods);
    }

    fn texture(section: &str, filename: &str) -> IniResource {
        IniResource {
            section: section.to_string(),
            filename: Some(filename.to_string()),
            ..IniResource::default()
        }
    }

    #[test]
    fn an_ib_name_beats_a_sibling_sections_data_map() {
        let visible = vec![
            texture("ResourceBody1BNormalMap", "Body1BNormalMap.dds"),
            texture("ResourceBody1BDiffuse", "Body1BDiffuse.dds"),
        ];
        let index = IniResource {
            section: "ResourceBody1BIB".to_string(),
            filename: Some("Body1B.ib".to_string()),
            ..IniResource::default()
        };

        let mut warnings = Vec::new();
        let material = load_texture(
            Path::new("."),
            &visible,
            "body1b",
            Some("resourcebody1bnormmap"),
            Some(&index),
            Some(&Harvest::default()),
            &mut warnings,
            &mut TextureCache::default(),
        )
        .material;

        assert_eq!(material.as_deref(), Some("Body1BDiffuse.dds"));
    }

    #[test]
    fn never_uses_a_normal_map_as_the_colour_source() {
        let visible = vec![texture("ResourceKnifeNormalMap", "KnifeNormalMap.dds")];

        let mut warnings = Vec::new();
        let texture = load_texture(
            Path::new("."),
            &visible,
            "knife",
            Some("resourceknifenormalmap"),
            None,
            None,
            &mut warnings,
            &mut TextureCache::default(),
        );

        assert!(texture.key.is_none());
        assert!(texture.material.is_none());
    }

    #[test]
    fn resolves_a_redeclared_resource_inside_the_draws_own_ini_folder() {
        let root = Path::new(".");
        let seed_dir = root.join("Seed");
        let funnel_dir = root.join("Funnel");

        // Both sub-INIs declare `[Resource_Body_Diffuse]` with different files.
        let mut seed_body = texture("Resource_Body_Diffuse", "Tex\\body.dds");
        seed_body.base_dir = Some(seed_dir.clone());
        let mut funnel_body = texture("Resource_Body_Diffuse", "Fuyou.dds");
        funnel_body.base_dir = Some(funnel_dir);
        // Funnel sorts first, so a global first-match would pick its atlas.
        let visible = vec![&funnel_body, &seed_body];

        let chosen = named_resource(&visible, "resource_body_diffuse", Some(seed_dir.as_path()))
            .expect("same-folder definition");
        assert_eq!(chosen.filename.as_deref(), Some("Tex\\body.dds"));

        // No same-folder candidate: fall back to the global match so
        // texture-only INIs that live away from the mesh still resolve.
        let chosen = named_resource(
            &visible,
            "resource_body_diffuse",
            Some(Path::new("elsewhere")),
        )
        .expect("global fallback");
        assert_eq!(chosen.filename.as_deref(), Some("Fuyou.dds"));
    }

    #[test]
    fn skips_declared_but_missing_identity_textures() {
        let dir = std::env::temp_dir().join(format!("zzmm-tex-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        // The bound atlas exists; the IB-named alternative was declared in the
        // INI but never shipped (Yuzuha's outfit).
        std::fs::write(dir.join("Tenga.dds"), b"not a dds").expect("write atlas");

        let mut body = texture("ResourceBody.Tenga", "Tenga.dds");
        body.base_dir = Some(dir.clone());
        let mut outfit = texture("ResourceYuzuhaOutfitADiffuse", "YuzuhaOutfitADiffuse.dds");
        outfit.base_dir = Some(dir.clone());
        let visible = vec![outfit, body];

        let index = IniResource {
            section: "ResourceYuzuhaOutfitAIB".to_string(),
            filename: Some("YuzuhaOutfitA.ib".to_string()),
            base_dir: Some(dir.clone()),
            ..IniResource::default()
        };

        let mut harvest = Harvest::default();
        harvest.index_texture_section.insert(
            "resourceyuzuhaoutfitaib".to_string(),
            "textureoverrideyuzuhaskina".to_string(),
        );
        harvest.index_texture.insert(
            "resourceyuzuhaoutfitaib".to_string(),
            "resourcebody.tenga".to_string(),
        );

        let mut warnings = Vec::new();
        let picked = load_texture(
            &dir,
            &visible,
            "yuzuhaoutfit",
            Some("resourcebody.tenga"),
            Some(&index),
            Some(&harvest),
            &mut warnings,
            &mut TextureCache::default(),
        );

        assert_eq!(picked.material.as_deref(), Some("Tenga.dds"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn decodes_each_colour_map_only_once() {
        let dir = std::env::temp_dir().join(format!("zzmm-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");

        // A 2x2 uncompressed BGRA DDS, so the first load really decodes pixels.
        let mut dds = vec![0u8; 128];
        dds[0..4].copy_from_slice(b"DDS ");
        dds[4..8].copy_from_slice(&124u32.to_le_bytes());
        dds[12..16].copy_from_slice(&2u32.to_le_bytes());
        dds[16..20].copy_from_slice(&2u32.to_le_bytes());
        dds[88..92].copy_from_slice(&32u32.to_le_bytes());
        dds[92..96].copy_from_slice(&0x00FF_0000u32.to_le_bytes());
        dds[96..100].copy_from_slice(&0x0000_FF00u32.to_le_bytes());
        dds[100..104].copy_from_slice(&0x0000_00FFu32.to_le_bytes());
        dds[104..108].copy_from_slice(&0xFF00_0000u32.to_le_bytes());
        dds.extend_from_slice(&[0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255]);

        let path = dir.join("SharedAtlas.dds");
        std::fs::write(&path, &dds).expect("write dds");

        // The same atlas is bound by every part of a mesh; it must be decoded
        // and encoded once, not once per part.
        let mut cache = TextureCache::default();
        let first = cache.load(&path, true).expect("first load");
        let second = cache.load(&path, true).expect("second load");

        assert!(Arc::ptr_eq(&first, &second), "the second read reuses the first decode");
        assert_eq!(cache.entries.len(), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ignores_stale_and_backup_ini_names() {
        assert!(is_ignored_ini_name("disabled_backup_1.merged.ini"));
        assert!(is_ignored_ini_name("old seed.ini"));
        assert!(is_ignored_ini_name("backup_body.ini"));
        assert!(is_ignored_ini_name("~temp.ini"));
        assert!(is_ignored_ini_name("body - copy.ini"));
        assert!(!is_ignored_ini_name("body.ini"));
        assert!(!is_ignored_ini_name("seed.ini"));
    }

    #[test]
    fn prefers_the_self_named_index_over_a_cross_draw_alias() {
        let buffers = vec![
            IniResource {
                section: "ResourceBellelegsPosition".to_string(),
                filename: Some("BellelegsPosition.buf".to_string()),
                ..IniResource::default()
            },
            IniResource {
                section: "ResourceBellelegsAIB".to_string(),
                filename: Some("BellelegsA.ib".to_string()),
                format: Some("DXGI_FORMAT_R32_UINT".to_string()),
                ..IniResource::default()
            },
            IniResource {
                section: "ResourceBellebodyAIB".to_string(),
                filename: Some("BellebodyA.ib".to_string()),
                format: Some("DXGI_FORMAT_R32_UINT".to_string()),
                ..IniResource::default()
            },
        ];

        // The body section binds the legs IB while drawing the body VB, so the
        // alias table claims the body IB belongs to the legs as well.
        let mut harvest = Harvest::default();
        harvest.index_position.insert(
            "resourcebellebodyaib".to_string(),
            "ResourceBellelegsVB".to_string(),
        );
        harvest
            .bound_indices
            .insert("resourcebellebodyaib".to_string());
        harvest
            .bound_indices
            .insert("resourcebellelegsaib".to_string());

        let plans = select_index_plan(
            Path::new("."),
            &buffers,
            "bellelegs",
            "ResourceBellelegsPosition",
            0,
            &harvest,
            &HashMap::new(),
            &HashMap::new(),
        );

        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].resource.section, "ResourceBellelegsAIB");
    }

    #[test]
    fn splits_character_and_component_from_mesh_names() {
        assert_eq!(
            split_character_name("nekomatabody"),
            Some(("nekomata".to_string(), "body".to_string()))
        );
        assert_eq!(
            split_character_name("nekomatalegs"),
            Some(("nekomata".to_string(), "legs".to_string()))
        );
        assert_eq!(
            split_character_name("yixuancoat"),
            Some(("yixuan".to_string(), "coat".to_string()))
        );
        // A third-party prefix breaks the leading alphabetic run.
        assert_eq!(split_character_name("a_special_daytriggerhair"), None);
        assert_eq!(character_token("Yanagimod"), Some("yanagi".to_string()));
        assert_eq!(character_token("YiXuanMod"), Some("yixuan".to_string()));
    }

    #[test]
    fn library_only_borrows_body_atlases_for_body_parts() {
        let entry = |path: &str, character: &str, component: &str| TextureEntry {
            path: PathBuf::from(path),
            character: character.to_string(),
            component: (!component.is_empty()).then(|| component.to_string()),
            is_head: is_head_texture(component),
        };
        let library = TextureLibrary {
            entries: vec![
                entry("mods/skin/NekomataBodyADiffuse.dds", "nekomata", "body"),
                entry("mods/skin/YiXuanBodyADiffuse.dds", "yixuan", "body"),
            ],
        };
        let root = Path::new("mods/current");

        // Legs are drawn on the body sheet, so the sibling atlas is valid.
        assert_eq!(
            library.find("nekomatalegs", "nekomata", root),
            Some(PathBuf::from("mods/skin/NekomataBodyADiffuse.dds"))
        );
        // A coat has its own UV island; painting it with the body sheet is wrong.
        assert_eq!(library.find("yixuancoat", "yixuan", root), None);
        // Hair is never borrowed from a body sheet.
        assert_eq!(library.find("yanagihair", "yanagi", root), None);
    }
}

/// Resource `filename` resolution. 3DMigoto resolves a declared file against
/// the folder of the INI that declares it; a same-named file living in another
/// variant's folder must never be substituted for it.
#[cfg(test)]
mod resource_path_tests {
    use super::*;

    fn vertex_buffer(vertices: usize) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(vertices * 40);
        for index in 0..vertices {
            let base = index as f32 * 0.1;
            for value in [base, 0.0, base] {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            bytes.extend_from_slice(&[0u8; 28]);
        }
        bytes
    }

    fn index_buffer(indices: &[u16]) -> Vec<u8> {
        indices
            .iter()
            .flat_map(|index| index.to_le_bytes())
            .collect()
    }

    fn temp_mods(name: &str) -> PathBuf {
        let mods = std::env::temp_dir().join(format!("zzmm-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&mods);
        mods
    }

    fn texture(section: &str, filename: &str) -> IniResource {
        IniResource {
            section: section.to_string(),
            filename: Some(filename.to_string()),
            ..IniResource::default()
        }
    }

    #[test]
    fn a_relative_path_resolves_inside_the_declaring_inis_folder() {
        // Both variants ship the same file names; only the declared variant's
        // files may be used. The previous resolution joined the path onto the
        // INI *file* and then searched the mod by name, which returned
        // `Variant.01`'s buffer for the active `Variant.02` draw.
        let mods = temp_mods("variant-paths");
        let root = mods.join("VariantMod");
        for variant in ["Variant.01", "Variant.02"] {
            std::fs::create_dir_all(root.join(variant)).expect("variant dir");
        }
        std::fs::write(root.join("Variant.01/BodyPosition.buf"), vertex_buffer(4)).expect("vb 1");
        std::fs::write(root.join("Variant.02/BodyPosition.buf"), vertex_buffer(8)).expect("vb 2");
        std::fs::write(root.join("Variant.01/Body.ib"), index_buffer(&[0, 1, 2, 1, 2, 3]))
            .expect("ib 1");
        std::fs::write(
            root.join("Variant.02/Body.ib"),
            index_buffer(&[0, 1, 2, 1, 2, 3, 4, 5, 6, 7, 4, 6]),
        )
        .expect("ib 2");
        std::fs::write(
            root.join("variant.ini"),
            "[Constants]\r\n\
             global persist $v = 1\r\n\
             \r\n\
             [ResourceBodyPosition.0]\r\n\
             filename = .\\Variant.01\\BodyPosition.buf\r\n\
             stride = 40\r\n\
             \r\n\
             [ResourceBodyPosition.1]\r\n\
             filename = .\\Variant.02\\BodyPosition.buf\r\n\
             stride = 40\r\n\
             \r\n\
             [ResourceBodyIB.0]\r\n\
             filename = .\\Variant.01\\Body.ib\r\n\
             format = DXGI_FORMAT_R16_UINT\r\n\
             \r\n\
             [ResourceBodyIB.1]\r\n\
             filename = .\\Variant.02\\Body.ib\r\n\
             format = DXGI_FORMAT_R16_UINT\r\n\
             \r\n\
             [TextureOverrideBody]\r\n\
             hash = abc\r\n\
             if $v == 0\r\n\
             \tvb0 = ResourceBodyPosition.0\r\n\
             \tib = ResourceBodyIB.0\r\n\
             \tdrawindexed = 6, 0, 0\r\n\
             else\r\n\
             \tvb0 = ResourceBodyPosition.1\r\n\
             \tib = ResourceBodyIB.1\r\n\
             \tdrawindexed = 12, 0, 0\r\n\
             endif\r\n",
        )
        .expect("ini");

        let preview = build_preview(&mods, "VariantMod", None, true).expect("preview");
        assert_eq!(preview.parts.len(), 1);
        assert_eq!(preview.parts[0].vertex_count, 8, "active variant's position buffer");
        assert_eq!(preview.parts[0].triangle_count, 4, "active variant's index buffer");

        // The other variant still resolves to its own files.
        let other = build_preview(
            &mods,
            "VariantMod",
            Some(vec![PreviewToggleValue {
                name: "v".to_string(),
                value: "0".to_string(),
            }]),
            true,
        )
        .expect("preview");
        assert_eq!(other.parts[0].vertex_count, 4);
        assert_eq!(other.parts[0].triangle_count, 2);

        let _ = std::fs::remove_dir_all(&mods);
    }

    #[test]
    fn a_missing_relative_path_is_reported_and_never_substituted() {
        // `Variant.02` ships no `Body.ib`; `Variant.01`'s must not stand in for
        // it. The head slice keeps the preview alive so the warning is
        // observable on a successful build.
        let mods = temp_mods("missing-path");
        let root = mods.join("MissingMod");
        std::fs::create_dir_all(root.join("Variant.01")).expect("variant 1");
        std::fs::create_dir_all(root.join("Variant.02")).expect("variant 2");
        std::fs::write(root.join("Variant.02/BodyPosition.buf"), vertex_buffer(9)).expect("vb");
        std::fs::write(root.join("Variant.01/Body.ib"), index_buffer(&[0, 1, 2, 1, 2, 3]))
            .expect("foreign ib");
        std::fs::write(root.join("Variant.02/HeadPosition.buf"), vertex_buffer(3)).expect("head vb");
        std::fs::write(root.join("Variant.02/Head.ib"), index_buffer(&[0, 1, 2])).expect("head ib");
        std::fs::write(
            root.join("missing.ini"),
            "[ResourceBodyPosition]\r\n\
             filename = .\\Variant.02\\BodyPosition.buf\r\n\
             stride = 40\r\n\
             \r\n\
             [ResourceBodyIB]\r\n\
             filename = .\\Variant.02\\Body.ib\r\n\
             format = DXGI_FORMAT_R16_UINT\r\n\
             \r\n\
             [ResourceHeadPosition]\r\n\
             filename = .\\Variant.02\\HeadPosition.buf\r\n\
             stride = 40\r\n\
             \r\n\
             [ResourceHeadIB]\r\n\
             filename = .\\Variant.02\\Head.ib\r\n\
             format = DXGI_FORMAT_R16_UINT\r\n\
             \r\n\
             [TextureOverrideBody]\r\n\
             hash = abc\r\n\
             vb0 = ResourceBodyPosition\r\n\
             ib = ResourceBodyIB\r\n\
             drawindexed = 6, 0, 0\r\n\
             \r\n\
             [TextureOverrideHead]\r\n\
             hash = def\r\n\
             vb0 = ResourceHeadPosition\r\n\
             ib = ResourceHeadIB\r\n\
             drawindexed = 3, 0, 0\r\n",
        )
        .expect("ini");

        let preview = build_preview(&mods, "MissingMod", None, true).expect("preview");
        assert!(
            preview
                .warnings
                .iter()
                .any(|warning| warning.contains("Body.ib was not found on disk")),
            "missing buffer must be reported: {:?}",
            preview.warnings
        );
        assert_eq!(preview.parts.len(), 1, "{:?}", preview.parts);
        assert_eq!(preview.parts[0].name, "Head");
        assert!(
            preview.parts.iter().all(|part| part.triangle_count != 2),
            "the sibling variant's index buffer must not be used"
        );

        let _ = std::fs::remove_dir_all(&mods);
    }

    #[test]
    fn a_bare_file_name_still_resolves_from_a_nested_ini() {
        // An INI in a subfolder may name a file that lives beside the mod root;
        // that documented fallback must survive the stricter path handling.
        let mods = temp_mods("bare-name");
        let root = mods.join("BareMod");
        std::fs::create_dir_all(root.join("sub")).expect("sub dir");
        std::fs::write(root.join("SharedPosition.buf"), vertex_buffer(4)).expect("vb");
        std::fs::write(root.join("Shared.ib"), index_buffer(&[0, 1, 2, 1, 2, 3])).expect("ib");
        std::fs::write(
            root.join("sub/part.ini"),
            "[ResourceSharedPosition]\r\n\
             filename = SharedPosition.buf\r\n\
             stride = 40\r\n\
             \r\n\
             [ResourceSharedIB]\r\n\
             filename = Shared.ib\r\n\
             format = DXGI_FORMAT_R16_UINT\r\n\
             \r\n\
             [TextureOverrideShared]\r\n\
             hash = abc\r\n\
             vb0 = ResourceSharedPosition\r\n\
             ib = ResourceSharedIB\r\n\
             drawindexed = 6, 0, 0\r\n",
        )
        .expect("ini");

        let preview = build_preview(&mods, "BareMod", None, true).expect("preview");
        assert_eq!(preview.parts.len(), 1);
        assert_eq!(preview.parts[0].vertex_count, 4);
        assert_eq!(preview.parts[0].triangle_count, 2);

        let _ = std::fs::remove_dir_all(&mods);
    }

    #[test]
    fn a_nested_ini_resolves_a_path_written_from_the_mod_root() {
        // The INI lives in `sub/`, so its own folder is the first base; the
        // declared `Model/...` path is written from the mod root instead. Both
        // readings are the declared path, so the second one must be tried.
        let mods = temp_mods("nested-ini");
        let root = mods.join("NestedMod");
        std::fs::create_dir_all(root.join("sub")).expect("sub dir");
        std::fs::create_dir_all(root.join("Model")).expect("model dir");
        std::fs::write(root.join("Model/BodyPosition.buf"), vertex_buffer(6)).expect("vb");
        std::fs::write(
            root.join("Model/BodyIndex.ib"),
            index_buffer(&[0, 1, 2, 1, 2, 3, 4, 5, 3]),
        )
        .expect("ib");
        std::fs::write(
            root.join("sub/part.ini"),
            "[ResourceBodyPosition]\r\n\
             filename = Model/BodyPosition.buf\r\n\
             stride = 40\r\n\
             \r\n\
             [ResourceBodyIB]\r\n\
             filename = Model/BodyIndex.ib\r\n\
             format = DXGI_FORMAT_R16_UINT\r\n\
             \r\n\
             [TextureOverrideBody]\r\n\
             hash = abc\r\n\
             vb0 = ResourceBodyPosition\r\n\
             ib = ResourceBodyIB\r\n\
             drawindexed = 9, 0, 0\r\n",
        )
        .expect("ini");

        let preview = build_preview(&mods, "NestedMod", None, true).expect("preview");
        assert_eq!(preview.parts.len(), 1);
        assert_eq!(preview.parts[0].vertex_count, 6);
        assert_eq!(preview.parts[0].triangle_count, 3);
        assert!(preview.warnings.is_empty(), "{:?}", preview.warnings);

        let _ = std::fs::remove_dir_all(&mods);
    }

    #[test]
    fn a_parent_step_that_stays_inside_the_mod_still_resolves() {
        // Installed mods reach shared files one level up
        // (`resources/..\textures\body\Blue.dds`); containment must allow that
        // while still refusing a step above the mod folder.
        let mods = temp_mods("parent-step");
        let root = mods.join("ParentMod");
        std::fs::create_dir_all(root.join("resources")).expect("ini dir");
        std::fs::create_dir_all(root.join("Model")).expect("model dir");
        std::fs::write(root.join("Model/BodyPosition.buf"), vertex_buffer(6)).expect("vb");
        std::fs::write(
            root.join("Model/BodyIndex.ib"),
            index_buffer(&[0, 1, 2, 1, 2, 3, 4, 5, 3]),
        )
        .expect("ib");
        std::fs::write(
            root.join("resources/part.ini"),
            "[ResourceBodyPosition]\r\n\
             filename = ..\\Model\\BodyPosition.buf\r\n\
             stride = 40\r\n\
             \r\n\
             [ResourceBodyIB]\r\n\
             filename = ..\\Model\\BodyIndex.ib\r\n\
             format = DXGI_FORMAT_R16_UINT\r\n\
             \r\n\
             [TextureOverrideBody]\r\n\
             hash = abc\r\n\
             vb0 = ResourceBodyPosition\r\n\
             ib = ResourceBodyIB\r\n\
             drawindexed = 9, 0, 0\r\n",
        )
        .expect("ini");

        let preview = build_preview(&mods, "ParentMod", None, true).expect("preview");
        assert_eq!(preview.parts.len(), 1);
        assert_eq!(preview.parts[0].vertex_count, 6);
        assert_eq!(preview.parts[0].triangle_count, 3);
        assert!(preview.warnings.is_empty(), "{:?}", preview.warnings);

        let _ = std::fs::remove_dir_all(&mods);
    }

    #[test]
    fn path_normalisation_refuses_steps_above_the_mod_folder() {
        let root = Path::new("/mods/Mod");
        let resources = root.join("resources");

        // A step up from a subfolder stays inside the mod.
        assert_eq!(
            path_inside(root, &resources, "../textures/body/Blue.dds"),
            Some(root.join("textures/body/Blue.dds"))
        );
        // `.` segments and mixed steps normalise.
        assert_eq!(
            path_inside(root, &resources, "./.././Model/Body.buf"),
            Some(root.join("Model/Body.buf"))
        );
        // Climbing above the mod folder is refused.
        assert_eq!(path_inside(root, root, "../Leaked.buf"), None);
        assert_eq!(path_inside(root, &resources, "../../Leaked.buf"), None);
        // An absolute path outside the mod is refused.
        assert_eq!(path_inside(root, root, "C:/elsewhere/Leaked.buf"), None);
    }

    #[test]
    fn a_path_that_leaves_the_mod_folder_is_refused() {
        // The declared path walks out of the mod and a real file sits there.
        // The preview must not read it, and must say the buffer is missing.
        let mods = temp_mods("escape-path");
        let root = mods.join("EscapeMod");
        std::fs::create_dir_all(&root).expect("mod dir");
        std::fs::write(mods.join("LeakedPosition.buf"), vertex_buffer(9)).expect("outside vb");
        std::fs::write(root.join("HeadPosition.buf"), vertex_buffer(3)).expect("head vb");
        std::fs::write(root.join("Head.ib"), index_buffer(&[0, 1, 2])).expect("head ib");
        std::fs::write(
            root.join("escape.ini"),
            "[ResourceLeakedPosition]\r\n\
             filename = ..\\LeakedPosition.buf\r\n\
             stride = 40\r\n\
             \r\n\
             [ResourceHeadPosition]\r\n\
             filename = HeadPosition.buf\r\n\
             stride = 40\r\n\
             \r\n\
             [ResourceHeadIB]\r\n\
             filename = Head.ib\r\n\
             format = DXGI_FORMAT_R16_UINT\r\n\
             \r\n\
             [TextureOverrideLeaked]\r\n\
             hash = abc\r\n\
             vb0 = ResourceLeakedPosition\r\n\
             draw = 9, 0\r\n\
             \r\n\
             [TextureOverrideHead]\r\n\
             hash = def\r\n\
             vb0 = ResourceHeadPosition\r\n\
             ib = ResourceHeadIB\r\n\
             drawindexed = 3, 0, 0\r\n",
        )
        .expect("ini");

        let preview = build_preview(&mods, "EscapeMod", None, true).expect("preview");
        assert!(
            preview.warnings.iter().any(|warning| warning
                .contains("LeakedPosition.buf was not found on disk")),
            "the refused path must be reported: {:?}",
            preview.warnings
        );
        assert_eq!(preview.parts.len(), 1, "{:?}", preview.parts);
        assert_eq!(preview.parts[0].name, "Head");
        assert!(
            preview
                .parts
                .iter()
                .all(|part| part.vertex_count != 9 && part.triangle_count != 3),
            "a file outside the mod folder must never be read"
        );

        let _ = std::fs::remove_dir_all(&mods);
    }

    #[test]
    fn a_missing_path_is_never_filled_by_a_same_named_root_file() {
        // The declared `.\Variant.02\Body.ib` is absent; a same-named file sits
        // at the mod root. The path must not fall back to it.
        let mods = temp_mods("root-basename");
        let root = mods.join("RootNameMod");
        std::fs::create_dir_all(root.join("Variant.02")).expect("variant dir");
        std::fs::write(root.join("Variant.02/BodyPosition.buf"), vertex_buffer(9)).expect("vb");
        std::fs::write(root.join("Body.ib"), index_buffer(&[0, 1, 2, 1, 2, 3]))
            .expect("root ib");
        std::fs::write(root.join("HeadPosition.buf"), vertex_buffer(3)).expect("head vb");
        std::fs::write(root.join("Head.ib"), index_buffer(&[0, 1, 2])).expect("head ib");
        std::fs::write(
            root.join("rootname.ini"),
            "[ResourceBodyPosition]\r\n\
             filename = .\\Variant.02\\BodyPosition.buf\r\n\
             stride = 40\r\n\
             \r\n\
             [ResourceBodyIB]\r\n\
             filename = .\\Variant.02\\Body.ib\r\n\
             format = DXGI_FORMAT_R16_UINT\r\n\
             \r\n\
             [ResourceHeadPosition]\r\n\
             filename = HeadPosition.buf\r\n\
             stride = 40\r\n\
             \r\n\
             [ResourceHeadIB]\r\n\
             filename = Head.ib\r\n\
             format = DXGI_FORMAT_R16_UINT\r\n\
             \r\n\
             [TextureOverrideBody]\r\n\
             hash = abc\r\n\
             vb0 = ResourceBodyPosition\r\n\
             ib = ResourceBodyIB\r\n\
             drawindexed = 6, 0, 0\r\n\
             \r\n\
             [TextureOverrideHead]\r\n\
             hash = def\r\n\
             vb0 = ResourceHeadPosition\r\n\
             ib = ResourceHeadIB\r\n\
             drawindexed = 3, 0, 0\r\n",
        )
        .expect("ini");

        let preview = build_preview(&mods, "RootNameMod", None, true).expect("preview");
        assert!(
            preview
                .warnings
                .iter()
                .any(|warning| warning.contains("Body.ib was not found on disk")),
            "missing path must be reported: {:?}",
            preview.warnings
        );
        assert_eq!(preview.parts.len(), 1, "{:?}", preview.parts);
        assert_eq!(preview.parts[0].name, "Head");
        assert!(
            preview.parts.iter().all(|part| part.triangle_count != 2),
            "the root-level same-named file must not stand in for the missing path"
        );

        let _ = std::fs::remove_dir_all(&mods);
    }

    #[test]
    fn the_mod_root_ini_wins_a_position_tiebreak() {
        // Two INIs declare the same component, so one position is kept. The
        // sub-INI sorts first, so only the "declared by the mod-root INI"
        // tiebreak can pick the root one: its folder, not its file path, is
        // what makes it the primary declaration.
        let mods = temp_mods("root-tiebreak");
        let root = mods.join("RootTieMod");
        std::fs::create_dir_all(root.join("Root")).expect("root folder");
        std::fs::create_dir_all(root.join("aaa/Sub")).expect("sub folder");
        std::fs::write(root.join("Root/BodyPosition.buf"), vertex_buffer(6)).expect("root vb");
        std::fs::write(root.join("aaa/Sub/BodyPosition.buf"), vertex_buffer(3)).expect("sub vb");
        std::fs::write(
            root.join("mod.ini"),
            "[ResourceRootBodyPosition]\r\n\
             filename = Root/BodyPosition.buf\r\n\
             stride = 40\r\n",
        )
        .expect("root ini");
        std::fs::write(
            root.join("aaa/other.ini"),
            "[ResourceSubBodyPosition]\r\n\
             filename = Sub/BodyPosition.buf\r\n\
             stride = 40\r\n",
        )
        .expect("sub ini");

        let preview = build_preview(&mods, "RootTieMod", None, true).expect("preview");
        assert_eq!(preview.parts.len(), 1, "{:?}", preview.parts);
        assert_eq!(
            preview.parts[0].vertex_count, 6,
            "the mod-root INI's copy must win the tiebreak"
        );

        let _ = std::fs::remove_dir_all(&mods);
    }

    #[test]
    fn the_mod_root_ini_wins_an_index_tiebreak() {
        // Same component from a sub-INI (sorts first by section name) and from
        // the mod-root INI: the root declaration must be the surviving plan.
        let root = Path::new("/mods/RankMod");
        let sub = root.join("Sub");
        let resource = |section: &str, filename: &str, folder: &Path, ini: &Path| IniResource {
            section: section.to_string(),
            filename: Some(filename.to_string()),
            format: Some("DXGI_FORMAT_R32_UINT".to_string()),
            base_dir: Some(ini.to_path_buf()),
            resolve_dir: Some(folder.to_path_buf()),
            ..IniResource::default()
        };
        let buffers = vec![
            IniResource {
                section: "ResourceBodyPosition".to_string(),
                filename: Some("BodyPosition.buf".to_string()),
                stride: Some(40),
                base_dir: Some(root.join("mod.ini")),
                resolve_dir: Some(root.to_path_buf()),
                ..IniResource::default()
            },
            resource("ResourceBodyIBA", "BodyIB.ib", &sub, &sub.join("other.ini")),
            resource("ResourceBodyIBZ", "BodyIB.ib", root, &root.join("mod.ini")),
        ];

        let plans = select_index_plan(
            root,
            &buffers,
            "body",
            "ResourceBodyPosition",
            0,
            &Harvest::default(),
            &HashMap::new(),
            &HashMap::new(),
        );

        assert_eq!(plans.len(), 1, "{:?}", plans.len());
        assert_eq!(
            plans[0].resource.section, "ResourceBodyIBZ",
            "the mod-root INI's index buffer must win the tiebreak"
        );
    }

    #[test]
    fn a_texture_scope_prefers_the_draws_own_folder() {
        // Both sub-INIs redeclare `Resource_Body_Diffuse`; the draw comes from
        // `Seed`, so its folder's definition must win even though `Funnel`
        // sorts first. The scope is a folder, not an INI file path.
        let root = Path::new("/mods/ScopeMod");
        let seed = root.join("Seed");
        let funnel = root.join("Funnel");

        let mut funnel_body = texture("Resource_Body_Diffuse", "Fuyou.dds");
        funnel_body.resolve_dir = Some(funnel);
        let mut seed_body = texture("Resource_Body_Diffuse", "Tex\\body.dds");
        seed_body.resolve_dir = Some(seed.clone());
        let visible = vec![&funnel_body, &seed_body];

        let index = IniResource {
            section: "ResourceYuzuhaSkinAIB".to_string(),
            resolve_dir: Some(seed.clone()),
            ..IniResource::default()
        };

        let chosen = named_resource(&visible, "resource_body_diffuse", index.scope_dir())
            .expect("same-folder definition");
        assert_eq!(chosen.filename.as_deref(), Some("Tex\\body.dds"));
    }

    #[cfg(windows)]
    fn make_dir_link(link: &Path, target: &Path) -> bool {
        std::process::Command::new("cmd")
            .arg("/C")
            .arg("mklink")
            .arg("/J")
            .arg(link)
            .arg(target)
            .output()
            .map(|output| output.status.success())
            .unwrap_or(false)
    }

    #[cfg(unix)]
    fn make_dir_link(link: &Path, target: &Path) -> bool {
        std::os::unix::fs::symlink(target, link).is_ok()
    }

    #[cfg(not(any(windows, unix)))]
    fn make_dir_link(_link: &Path, _target: &Path) -> bool {
        false
    }

    #[test]
    fn a_directory_link_out_of_the_mod_is_refused() {
        // The mod contains a directory link to a folder outside itself that
        // holds a real buffer. Lexically the path is inside the mod, so only
        // the canonical containment check can refuse it.
        let mods = temp_mods("dir-link");
        let root = mods.join("LinkMod");
        std::fs::create_dir_all(&root).expect("mod dir");
        let outside = mods.join("outside");
        std::fs::create_dir_all(&outside).expect("outside dir");
        std::fs::write(outside.join("LeakedPosition.buf"), vertex_buffer(9)).expect("outside vb");
        std::fs::write(root.join("HeadPosition.buf"), vertex_buffer(3)).expect("head vb");
        std::fs::write(root.join("Head.ib"), index_buffer(&[0, 1, 2])).expect("head ib");
        std::fs::write(
            root.join("link.ini"),
            "[ResourceLeakedPosition]\r\n\
             filename = linked/LeakedPosition.buf\r\n\
             stride = 40\r\n\
             \r\n\
             [ResourceHeadPosition]\r\n\
             filename = HeadPosition.buf\r\n\
             stride = 40\r\n\
             \r\n\
             [ResourceHeadIB]\r\n\
             filename = Head.ib\r\n\
             format = DXGI_FORMAT_R16_UINT\r\n\
             \r\n\
             [TextureOverrideLeaked]\r\n\
             hash = abc\r\n\
             vb0 = ResourceLeakedPosition\r\n\
             draw = 9, 0\r\n\
             \r\n\
             [TextureOverrideHead]\r\n\
             hash = def\r\n\
             vb0 = ResourceHeadPosition\r\n\
             ib = ResourceHeadIB\r\n\
             drawindexed = 3, 0, 0\r\n",
        )
        .expect("ini");

        if !make_dir_link(&root.join("linked"), &outside) {
            eprintln!("skipping: this environment cannot create a directory link");
            let _ = std::fs::remove_dir_all(&mods);
            return;
        }

        let preview = build_preview(&mods, "LinkMod", None, true).expect("preview");
        assert!(
            preview
                .warnings
                .iter()
                .any(|warning| warning.contains("LeakedPosition.buf was not found on disk")),
            "a linked file outside the mod must be reported: {:?}",
            preview.warnings
        );
        assert_eq!(preview.parts.len(), 1, "{:?}", preview.parts);
        assert_eq!(preview.parts[0].name, "Head");
        assert!(
            preview.parts.iter().all(|part| part.vertex_count != 9),
            "a file reached through a link out of the mod must never be read"
        );

        let _ = std::fs::remove_dir(&root.join("linked"));
        let _ = std::fs::remove_dir_all(&mods);
    }

    #[test]
    fn decodes_modding_studio_toggle_labels_from_comment_metadata() {
        use base64::{engine::general_purpose::STANDARD, Engine as _};

        let payload = STANDARD.encode(
            r#"{"version":4,"toggles":{"a82f705d99614a4dbbb4730b24879f9c":{"name":"Short"}}}"#,
        );
        let parsed = vec![(
            "test.ini".to_string(),
            PathBuf::from("test.ini"),
            parser::split_lines(&format!("; Modding Studio toggle data: {payload}\n")),
        )];
        let labels = ms_toggle_labels(&parsed);
        assert_eq!(
            labels
                .get("ms_toggle_a82f705d99614a4dbbb4730b24879f9c")
                .map(String::as_str),
            Some("Short")
        );
    }

    fn tiny_rgba_dds(r: u8, g: u8, b: u8, a: u8) -> Vec<u8> {
        let mut out = vec![0u8; 128 + 4 * 4 * 4];
        out[0..4].copy_from_slice(b"DDS ");
        out[4..8].copy_from_slice(&124u32.to_le_bytes()); // dwSize
        out[8..12].copy_from_slice(&0x0002_1007u32.to_le_bytes()); // flags
        out[12..16].copy_from_slice(&4u32.to_le_bytes()); // height
        out[16..20].copy_from_slice(&4u32.to_le_bytes()); // width
        out[76..80].copy_from_slice(&32u32.to_le_bytes()); // pf size
        out[80..84].copy_from_slice(&0x41u32.to_le_bytes()); // DDPF_RGB | DDPF_ALPHAPIXELS
        out[88..92].copy_from_slice(&32u32.to_le_bytes()); // rgb bit count
        out[92..96].copy_from_slice(&0x0000_00ffu32.to_le_bytes()); // R
        out[96..100].copy_from_slice(&0x0000_ff00u32.to_le_bytes()); // G
        out[100..104].copy_from_slice(&0x00ff_0000u32.to_le_bytes()); // B
        out[104..108].copy_from_slice(&0xff00_0000u32.to_le_bytes()); // A
        for pixel in out[128..].chunks_exact_mut(4) {
            pixel.copy_from_slice(&[r, g, b, a]);
        }
        out
    }

    #[test]
    fn lindverne_merged_skeleton_pool_renders_and_filters_ui_panel_toggles() {
        let mods = temp_mods("lindverne-pool");
        let root = mods.join("LindverneMod");
        std::fs::create_dir_all(root.join("k")).expect("dir");

        // 6 vertices, stride 40 (positions + authored normals + tangents)
        let mut pos_bytes = Vec::new();
        let verts: [[f32; 3]; 6] = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.5, 1.0, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.5, 2.0, 0.0],
        ];
        for p in &verts {
            for c in p {
                pos_bytes.extend_from_slice(&c.to_le_bytes());
            }
            // Authored unit normal (0, 0, 1)
            for c in [0.0f32, 0.0, 1.0] {
                pos_bytes.extend_from_slice(&c.to_le_bytes());
            }
            // Tangent (1, 0, 0, 1)
            for c in [1.0f32, 0.0, 0.0, 1.0] {
                pos_bytes.extend_from_slice(&c.to_le_bytes());
            }
        }
        std::fs::write(root.join("c0975bbf-Position.buf"), &pos_bytes).expect("pos");

        let mut ib_bytes = Vec::new();
        for idx in [0u32, 1, 2, 3, 4, 5] {
            ib_bytes.extend_from_slice(&idx.to_le_bytes());
        }
        std::fs::write(root.join("c0975bbf-64986-0.ib"), &ib_bytes).expect("ib");

        // Main INI: ZZMS compute-skinned Pool + DRAW_TYPE/VERTEX_COUNT + GameVb0 restore
        std::fs::write(
            root.join("Lindverne.ini"),
            "[Constants]\n\
             global persist $outfit = 0\n\
             global $active0 = 0\n\
             [KeyOutfit]\n\
             key = alt 5\n\
             type = cycle\n\
             $outfit = 0, 1\n\
             [TextureOverride_VB_c0975bbf_Blend]\n\
             hash = 11111111\n\
             if DRAW_TYPE == 2 || DRAW_TYPE == 4\n\
               $active0 = 1\n\
             elif DRAW_TYPE == 1 && VERTEX_COUNT == 6\n\
               run = CustomShaderZZMS_Skin_c0975bbf\n\
             endif\n\
             [CustomShaderZZMS_Skin_c0975bbf]\n\
             cs-t1 = ref ResourceZZMS_SkinPosition_c0975bbf\n\
             cs-u0 = ref PoolZZMS_Out_c0975bbf[$zzms_o0]\n\
             dispatch = 1, 1, 1\n\
             [TextureOverride_IB_c0975bbf]\n\
             hash = 22222222\n\
             ResourceZZMS_GameVb0 = ref vb0\n\
             vb0 = ref PoolZZMS_Out_c0975bbf[$zzms_o0]\n\
             ib = Resource_IB_c0975bbf\n\
             drawindexed = 3, 0, 0\n\
             if $outfit == 1\n\
               drawindexed = 3, 3, 0\n\
             endif\n\
             vb0 = ref ResourceZZMS_GameVb0\n\
             [ResourceZZMS_SkinPosition_c0975bbf]\n\
             type = Buffer\n\
             stride = 40\n\
             filename = c0975bbf-Position.buf\n\
             [Resource_IB_c0975bbf]\n\
             format = DXGI_FORMAT_R32_UINT\n\
             filename = c0975bbf-64986-0.ib\n\
             [ResourceZZMS_GameVb0]\n",
        )
        .expect("main ini");

        // Secondary 2D overlay panel INI with mouse-only $fade + row comment label
        std::fs::write(
            root.join("k/1.ini"),
            "[Constants]\n\
             global $fade = 0\n\
             [Present]\n\
             if $fade > 0\n\
               $fade = $fade - 1\n\
               ps-t100 = ResourceImageToRender\n\
               run = CustomShaderPanel\n\
             endif\n\
             [CustomShaderPanel]\n\
             o0 = set_viewport bb\n\
             draw = 4, 0\n\
             [KeyClick]\n\
             key = LBUTTON\n\
             run = CommandListClick\n\
             [CommandListClick]\n\
             ; Row 1: alt 5 - panties variant\n\
             $\\Lindverne\\outfit = ($\\Lindverne\\outfit + 1) % 2\n",
        )
        .expect("panel ini");

        let preview = build_preview(&mods, "LindverneMod", None, true).expect("preview");
        assert!(
            !preview.parts.is_empty(),
            "compute-skinned PoolZZMS_Out body must render, got warnings: {:?}",
            preview.warnings
        );

        let toggles = &preview.toggles;
        let names: Vec<&str> = toggles.iter().map(|t| t.name.as_str()).collect();
        assert!(names.contains(&"outfit"), "outfit toggle missing: {toggles:?}");
        assert!(!names.contains(&"fade"), "2D panel $fade leaked into toggles: {toggles:?}");
        let outfit = toggles.iter().find(|t| t.name == "outfit").unwrap();
        assert_eq!(outfit.label, "Panties Variant");

        let _ = std::fs::remove_dir_all(&mods);
    }

    #[test]
    fn gimi_orfix_ps_t0_normal_and_ps_t1_diffuse_binds_correctly() {
        let mods = temp_mods("gimi-orfix");
        let root = mods.join("GimiOrfixMod");
        std::fs::create_dir_all(&root).expect("dir");

        // 3 vertices, stride 40
        let mut pos_bytes = Vec::new();
        for p in [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
            for c in p {
                pos_bytes.extend_from_slice(&c.to_le_bytes());
            }
            pos_bytes.extend_from_slice(&[0u8; 28]);
        }
        std::fs::write(root.join("BodyPosition.buf"), &pos_bytes).expect("pos");

        // 3 UVs at offset 0 (stride 8, R32G32_FLOAT)
        let mut tc_bytes = Vec::new();
        for uv in [[0.0f32, 0.0], [1.0, 0.0], [0.0, 1.0]] {
            tc_bytes.extend_from_slice(&uv[0].to_le_bytes());
            tc_bytes.extend_from_slice(&uv[1].to_le_bytes());
        }
        std::fs::write(root.join("BodyTexcoord.buf"), &tc_bytes).expect("tc");

        let mut ib_bytes = Vec::new();
        for idx in [0u32, 1, 2] {
            ib_bytes.extend_from_slice(&idx.to_le_bytes());
        }
        std::fs::write(root.join("Body.ib"), &ib_bytes).expect("ib");

        // Create tiny valid 4x4 RGBA DDS files for normal and diffuse
        std::fs::write(root.join("BodyDiffuse.dds"), tiny_rgba_dds(200, 120, 80, 255))
            .expect("diffuse dds");
        std::fs::write(root.join("BodyNormalMap.dds"), tiny_rgba_dds(128, 128, 255, 255))
            .expect("normal dds");

        std::fs::write(
            root.join("Furina.ini"),
            "[TextureOverrideBodyPosition]\n\
             hash = 11111111\n\
             vb0 = ResourceBodyPosition\n\
             vb1 = ResourceBodyTexcoord\n\
             [TextureOverrideBodyIB]\n\
             hash = 22222222\n\
             ib = ResourceBodyIB\n\
             ps-t0 = ResourceBodyNormalMap\n\
             ps-t1 = ResourceBodyDiffuse\n\
             drawindexed = 3, 0, 0\n\
             [ResourceBodyPosition]\n\
             type = Buffer\n\
             stride = 40\n\
             filename = BodyPosition.buf\n\
             [ResourceBodyTexcoord]\n\
             type = Buffer\n\
             stride = 8\n\
             filename = BodyTexcoord.buf\n\
             [ResourceBodyIB]\n\
             format = DXGI_FORMAT_R32_UINT\n\
             filename = Body.ib\n\
             [ResourceBodyNormalMap]\n\
             filename = BodyNormalMap.dds\n\
             [ResourceBodyDiffuse]\n\
             filename = BodyDiffuse.dds\n",
        )
        .expect("ini");

        let preview = build_preview(&mods, "GimiOrfixMod", None, true).expect("preview");
        assert_eq!(preview.parts.len(), 1);
        let part = &preview.parts[0];
        assert!(part.texture.is_some(), "diffuse ps-t1 should bind");
        assert!(part.normal.is_some(), "normal ps-t0 should bind as normal");
        assert_ne!(part.texture, part.normal, "diffuse and normal must not be swapped or identical");
        let diffuse_view = preview.textures.get(part.texture.as_ref().unwrap()).unwrap();
        let normal_view = preview.textures.get(part.normal.as_ref().unwrap()).unwrap();
        assert!(diffuse_view.srgb);
        assert!(!normal_view.srgb);

        let _ = std::fs::remove_dir_all(&mods);
    }

    #[test]
    fn wwmi_vb4_texcoord_and_base_vertex_location_renders_correctly() {
        let mods = temp_mods("wwmi-vb4");
        let root = mods.join("WwmiMod");
        std::fs::create_dir_all(&root).expect("dir");

        // 6 vertices: 0..3 at y=0..1, 3..6 at y=10..11; drawindexed uses base_vertex = 3
        let mut pos_bytes = Vec::new();
        for p in [
            [0.0f32, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 10.0, 0.0],
            [1.0, 10.0, 0.0],
            [0.0, 11.0, 0.0],
        ] {
            for c in p {
                pos_bytes.extend_from_slice(&c.to_le_bytes());
            }
        }
        std::fs::write(root.join("CharPosition.buf"), &pos_bytes).expect("pos");

        // 6 texcoords on vb4 at offset 0 (R32G32_FLOAT)
        let mut tc_bytes = Vec::new();
        for uv in [
            [0.0f32, 0.0],
            [0.5, 0.0],
            [0.0, 0.5],
            [0.2, 0.2],
            [0.8, 0.2],
            [0.2, 0.8],
        ] {
            tc_bytes.extend_from_slice(&uv[0].to_le_bytes());
            tc_bytes.extend_from_slice(&uv[1].to_le_bytes());
        }
        std::fs::write(root.join("CharTexcoord.buf"), &tc_bytes).expect("tc");

        let mut ib_bytes = Vec::new();
        for idx in [0u32, 1, 2] {
            ib_bytes.extend_from_slice(&idx.to_le_bytes());
        }
        std::fs::write(root.join("Char.ib"), &ib_bytes).expect("ib");

        std::fs::write(
            root.join("Mod.ini"),
            "[TextureOverrideComponent0]\n\
             hash = 33333333\n\
             vb0 = ResourceCharPosition\n\
             vb4 = ResourceCharTexcoord\n\
             ib = ResourceCharIB\n\
             drawindexed = 3, 0, 3\n\
             [ResourceCharPosition]\n\
             type = Buffer\n\
             stride = 12\n\
             filename = CharPosition.buf\n\
             [ResourceCharTexcoord]\n\
             type = Buffer\n\
             stride = 8\n\
             filename = CharTexcoord.buf\n\
             [ResourceCharIB]\n\
             format = DXGI_FORMAT_R32_UINT\n\
             filename = Char.ib\n",
        )
        .expect("ini");

        let preview = build_preview(&mods, "WwmiMod", None, true).expect("preview");
        assert_eq!(preview.parts.len(), 1);
        assert_eq!(preview.parts[0].vertex_count, 3);
        assert!(!preview.parts[0].uvs.is_empty(), "vb4 texcoord should decode UVs");

        let _ = std::fs::remove_dir_all(&mods);
    }

    /// Lindverne b005 shape: a separate hash overrides `ib` with no `vb0`,
    /// so `tight_fit` pairs it with the character's obfuscated VB. Most of its
    /// triangles happen to land in two local clusters (head vs hand) so its
    /// median edge stays small, while a ~7% tail crosses between clusters and
    /// shoots spikes across the mesh. That unbound foreign IB must be dropped.
    #[test]
    fn drops_unbound_foreign_ib_with_cross_cluster_spikes() {
        let mods = temp_mods("foreign-cluster-ib");
        let root = mods.join("ForeignClusterMod");
        std::fs::create_dir_all(&root).expect("dir");

        // 800 vertices: 0..400 in a dense local grid near z=1.4 (head),
        // 400..800 in a dense local grid near x=0.6, z=0.9 (hand).
        let mut vb = Vec::with_capacity(800 * 40);
        for i in 0..800usize {
            let (ox, oz) = if i < 400 { (0.0f32, 1.4f32) } else { (0.6f32, 0.9f32) };
            let local = i % 400;
            let x = ox + (local % 20) as f32 * 0.005;
            let y = (local / 20) as f32 * 0.005;
            for c in [x, y, oz] {
                vb.extend_from_slice(&c.to_le_bytes());
            }
            vb.extend_from_slice(&[0u8; 28]);
        }
        std::fs::write(root.join("b007.buf"), &vb).expect("vb");

        // Clean body IB: 361*2 = 722 triangles inside cluster 0 + cluster 1,
        // never crossing between them.
        let mut clean_ib = Vec::new();
        for cluster in [0u32, 400u32] {
            for r in 0..19u32 {
                for c in 0..19u32 {
                    let a = cluster + r * 20 + c;
                    for idx in [a, a + 1, a + 20, a + 1, a + 21, a + 20] {
                        clean_ib.extend_from_slice(&idx.to_le_bytes());
                    }
                }
            }
        }
        std::fs::write(root.join("b001.buf"), &clean_ib).expect("clean ib");

        // Foreign IB: 360 triangles (above the 300-tri threshold): 330 local
        // triangles inside cluster 0 (small median) plus 30 triangles (~8%)
        // bridging cluster 0 and cluster 1 (cross-cluster spikes > 0.35*diag).
        let mut foreign_ib = Vec::new();
        for k in 0..330u32 {
            let a = (k % 18) + (k / 18) * 20;
            for idx in [a, a + 1, a + 20] {
                foreign_ib.extend_from_slice(&idx.to_le_bytes());
            }
        }
        for k in 0..30u32 {
            let a = k % 20;
            let b = 400 + (k % 20);
            for idx in [a, a + 1, b] {
                foreign_ib.extend_from_slice(&idx.to_le_bytes());
            }
        }
        std::fs::write(root.join("b005.buf"), &foreign_ib).expect("foreign ib");

        std::fs::write(
            root.join("q.ini"),
            "[ResourcePos]\n\
             type = Buffer\n\
             stride = 40\n\
             filename = b007.buf\n\
             [ResourceBodyIB]\n\
             type = Buffer\n\
             format = R32_UINT\n\
             stride = 4\n\
             filename = b001.buf\n\
             [ResourceForeignIB]\n\
             type = Buffer\n\
             format = R32_UINT\n\
             stride = 4\n\
             filename = b005.buf\n\
             [TextureOverrideVB]\n\
             hash = 11111111\n\
             vb0 = ResourcePos\n\
             [TextureOverrideBody]\n\
             hash = 22222222\n\
             handling = skip\n\
             ib = ResourceBodyIB\n\
             drawindexed = 4332, 0, 0\n\
             [TextureOverrideForeign]\n\
             hash = 33333333\n\
             handling = skip\n\
             ib = ResourceForeignIB\n\
             drawindexed = 1080, 0, 0\n",
        )
        .expect("ini");

        let preview = build_preview(&mods, "ForeignClusterMod", None, true).expect("preview");
        assert_eq!(preview.parts.len(), 1, "{:?}", preview.parts);
        assert_eq!(preview.parts[0].name, "b001");
        assert!(
            preview
                .warnings
                .iter()
                .any(|w| w.contains("Skipped b005") && w.contains("does not match")),
            "{:?}",
            preview.warnings
        );

        let _ = std::fs::remove_dir_all(&mods);
    }

    #[test]
    fn resolves_separate_this_diffuse_override_and_ignores_glowmap_data_slot() {
        let mods = temp_mods("separate-this-diffuse");
        let root = mods.join("SeparateDiffuseMod");
        std::fs::create_dir_all(&root).expect("dir");

        // Tiny valid 2x2 RGBA PNG encoded with the `png` crate.
        let mut png_bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png_bytes, 2, 2);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().expect("png header");
            writer
                .write_image_data(&[255, 80, 40, 255].repeat(4))
                .expect("png data");
        }
        std::fs::write(root.join("HeroADiffuse.png"), &png_bytes).expect("png");
        std::fs::write(root.join("HeroGlowMapp.png"), &png_bytes).expect("glow");

        let mut vb = Vec::new();
        for [x, y, z] in [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
            for c in [x, y, z] {
                vb.extend_from_slice(&c.to_le_bytes());
            }
            vb.extend_from_slice(&[0u8; 28]);
        }
        std::fs::write(root.join("HeroPosition.buf"), &vb).expect("vb");

        let mut ib = Vec::new();
        for idx in [0u32, 1, 2] {
            ib.extend_from_slice(&idx.to_le_bytes());
        }
        std::fs::write(root.join("HeroA.ib"), &ib).expect("ib");

        std::fs::write(
            root.join("Hero.ini"),
            "[ResourceHeroPosition]\n\
             type = Buffer\n\
             stride = 40\n\
             filename = HeroPosition.buf\n\
             [ResourceHeroAIB]\n\
             type = Buffer\n\
             format = DXGI_FORMAT_R32_UINT\n\
             filename = HeroA.ib\n\
             [ResourceHeroADiffuse]\n\
             filename = HeroADiffuse.png\n\
             [ResourceHero-GlowMapp]\n\
             filename = HeroGlowMapp.png\n\
             [TextureOverrideHeroPosition]\n\
             hash = 11111111\n\
             vb0 = ResourceHeroPosition\n\
             [TextureOverrideHeroA]\n\
             hash = 22222222\n\
             ib = ResourceHeroAIB\n\
             ps-t9 = ResourceHero-GlowMapp\n\
             drawindexed = 3, 0, 0\n\
             [TextureOverrideHeroADiffuse]\n\
             hash = 33333333\n\
             this = ResourceHeroADiffuse\n",
        )
        .expect("ini");

        let preview = build_preview(&mods, "SeparateDiffuseMod", None, true).expect("preview");
        assert_eq!(preview.parts.len(), 1, "{:?}", preview.parts);
        let tex_key = preview.parts[0]
            .texture
            .as_deref()
            .expect("PNG diffuse resolved despite ps-t9 GlowMapp");
        assert!(
            tex_key.to_ascii_lowercase().contains("heroadiffuse.png"),
            "expected HeroADiffuse.png, got {tex_key}"
        );

        let _ = std::fs::remove_dir_all(&mods);
    }

    #[test]
    fn inherits_compute_output_stride_and_applies_morph_deltas() {
        let mods = temp_mods("compute-morph-stride");
        let root = mods.join("ComputeMorphMod");
        std::fs::create_dir_all(&root).expect("dir");

        // 3 vertices, true stride 40, declared R32_UINT stride = 4 (Lindverne pattern).
        let mut vb = Vec::new();
        for [x, y, z] in [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
            for c in [x, y, z] {
                vb.extend_from_slice(&c.to_le_bytes());
            }
            vb.extend_from_slice(&[0u8; 28]);
        }
        std::fs::write(root.join("b007.buf"), &vb).expect("vb");

        // Morph delta buffer: 1 channel * 3 vertices * 4 f16 (R16G16B16A16_FLOAT).
        // Shifts vertex 0 by (0, +2.0, 0) in f16 (0x4000 = 2.0).
        let mut delta = Vec::new();
        for (i, _) in (0..3).enumerate() {
            let dy: u16 = if i == 0 { 0x4000 } else { 0x0000 };
            for h in [0u16, dy, 0u16, 0u16] {
                delta.extend_from_slice(&h.to_le_bytes());
            }
        }
        std::fs::write(root.join("b009.buf"), &delta).expect("delta");

        let mut ib = Vec::new();
        for idx in [0u32, 1, 2] {
            ib.extend_from_slice(&idx.to_le_bytes());
        }
        std::fs::write(root.join("b001.buf"), &ib).expect("ib");

        std::fs::write(
            root.join("q.ini"),
            "[Constants]\n\
             global persist $morph = 1\n\
             [ResourceSrc]\n\
             type = Buffer\n\
             format = R32_UINT\n\
             stride = 4\n\
             filename = b007.buf\n\
             [ResourceDelta]\n\
             type = Buffer\n\
             format = R16G16B16A16_FLOAT\n\
             stride = 8\n\
             filename = b009.buf\n\
             [ResourceOut]\n\
             type = RWBuffer\n\
             stride = 40\n\
             [ResourceIB]\n\
             type = Buffer\n\
             format = R32_UINT\n\
             filename = b001.buf\n\
             [CustomShaderMorph]\n\
             cs = hlsl/morph.hlsl\n\
             x162 = $morph\n\
             cs-t0 = ref ResourceSrc\n\
             cs-t1 = ref ResourceDelta\n\
             cs-u0 = ref ResourceOut\n\
             dispatch = 1,1,1\n\
             [TextureOverrideVB]\n\
             hash = 11111111\n\
             run = CustomShaderMorph\n\
             vb0 = ref ResourceOut\n\
             [TextureOverrideIB]\n\
             hash = 22222222\n\
             ib = ref ResourceIB\n\
             drawindexed = 3, 0, 0\n",
        )
        .expect("ini");

        let preview = build_preview(&mods, "ComputeMorphMod", None, true).expect("preview");
        assert_eq!(preview.parts.len(), 1);
        // No bogus stride warning when output RWBuffer supplies stride = 40.
        assert!(
            !preview.warnings.iter().any(|w| w.contains("stride")),
            "{:?}",
            preview.warnings
        );
        // The morphed vertex 0 moved +2.0 on Y, so decoded max Y exceeds 1.5!
        let decoded_positions = meshopt::decode_vertex_buffer::<[f32; 3]>(
            &preview.parts[0].positions,
            preview.parts[0].vertex_count as usize,
        )
        .expect("decoded positions");
        let max_y = decoded_positions
            .iter()
            .map(|p| p[1])
            .fold(f32::NEG_INFINITY, f32::max);
        assert!(max_y > 1.5, "positions={decoded_positions:?}");

        let _ = std::fs::remove_dir_all(&mods);
    }
}
