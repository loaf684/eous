use super::*;

#[cfg(test)]
mod tests {
    use super::*;

    /// A buffer the mod's compute shader fills has no file: the geometry the
    /// preview decodes is the file the shader reads (`Sunbringer Lindverne
    /// Bunny`, whose body is drawn from a `…Posed` copy of `…PosLind`).
    #[test]
    fn a_compute_filled_buffer_binds_the_file_it_copies_from() {
        let lines = parser::split_lines(
            "[TextureOverrideBodyPosition]\r\n\
             hash = 9d012702\r\n\
             run = CommandListCSPose\r\n\
             \r\n\
             [CommandListCSPose]\r\n\
             cs-t1 = copy ResourceBodyPosLind\r\n\
             cs-u0 = copy ResourceBodyPosed\r\n\
             run = CustomShaderCSPose\r\n\
             ResourceBodyPosed = copy cs-u0\r\n\
             cs-t1 = null\r\n\
             \r\n\
             [TextureOverrideBodyA]\r\n\
             hash = c0975bbf\r\n\
             vb0 = ResourceBodyPosed\r\n\
             vb1 = ResourceBodyTexcoord\r\n\
             ib = ResourceBodyIB\r\n\
             drawindexed = 3, 0, 0\r\n\
             \r\n\
             [ResourceBodyPosed]\r\n\
             type = Buffer\r\n\
             stride = 40\r\n\
             array = 8\r\n\
             \r\n\
             [ResourceBodyPosLind]\r\n\
             type = Buffer\r\n\
             stride = 40\r\n\
             filename = Buffer/BodyPos_Lind.buf\r\n\
             \r\n\
             [ResourceBodyTexcoord]\r\n\
             type = Buffer\r\n\
             stride = 20\r\n\
             filename = Buffer/BodyTexcoord.buf\r\n\
             \r\n\
             [ResourceBodyIB]\r\n\
             type = Buffer\r\n\
             format = DXGI_FORMAT_R32_UINT\r\n\
             filename = Buffer/BodyIB.buf\r\n",
        );

        let harvest = harvest(&lines, &state(&[]));
        assert!(harvest.bound_positions.contains("resourcebodyposed"));
        assert!(
            harvest.bound_positions.contains("resourcebodyposlind"),
            "{:?}",
            harvest.bound_positions
        );
        // The shader's other inputs are not positions, and the copy slot itself
        // is not a resource.
        assert!(!harvest.bound_positions.contains("cs-u0"));
    }

    /// Lindverne shape: a pose shader reads several numeric buffers
    /// (`cs-t0` positions, `cs-t1` blend, `cs-t2` skin, `cs-t3` an
    /// `ib`-bound index buffer) and none of them spells "position". Only
    /// the slot-0 input may become the posed buffer's position source;
    /// taking every input decoded index/blend/skin files against the
    /// posed buffer's vertex ranges for minutes and produced degenerate
    /// parts. The slot-0 file even declares an `R32_UINT` element format,
    /// which must not reclassify it as an index buffer.
    #[test]
    fn a_pose_shader_binds_only_its_slot0_input_as_the_position() {
        let lines = parser::split_lines(
            "[TextureOverrideBody]\r\n\
             hash = 9d012702\r\n\
             vb0 = ResourceBodyPosed\r\n\
             ib = ResourceIndexD\r\n\
             drawindexed = 3, 0, 0\r\n\
             \r\n\
             [TextureOverrideSkin]\r\n\
             hash = 12345678\r\n\
             vb2 = ResourceBlendB\r\n\
             \r\n\
             [CommandListPose]\r\n\
             cs-t0 = ref ResourcePosA\r\n\
             cs-t1 = ref ResourceBlendB\r\n\
             cs-t2 = ref ResourceSkinC\r\n\
             cs-t3 = ref ResourceIndexD\r\n\
             cs-u0 = ref ResourceBodyPosed\r\n\
             \r\n\
             [ResourceBodyPosed]\r\n\
             type = RWBuffer\r\n\
             stride = 40\r\n\
             array = 8\r\n\
             \r\n\
             [ResourcePosA]\r\n\
             type = Buffer\r\n\
             format = R32_UINT\r\n\
             stride = 4\r\n\
             filename = Buffer/b007.buf\r\n\
             \r\n\
             [ResourceBlendB]\r\n\
             type = Buffer\r\n\
             stride = 32\r\n\
             filename = Buffer/b012.buf\r\n\
             \r\n\
             [ResourceSkinC]\r\n\
             type = Buffer\r\n\
             stride = 16\r\n\
             filename = Buffer/b004.buf\r\n\
             \r\n\
             [ResourceIndexD]\r\n\
             type = Buffer\r\n\
             format = R32_UINT\r\n\
             stride = 4\r\n\
             filename = Buffer/b001.buf\r\n",
        );

        let harvest = harvest(&lines, &state(&[]));
        assert!(
            harvest.bound_positions.contains("resourceposa"),
            "{:?}",
            harvest.bound_positions
        );
        assert!(!harvest.bound_positions.contains("resourceblendb"));
        assert!(!harvest.bound_positions.contains("resourceskinc"));
        assert!(!harvest.bound_positions.contains("resourceindexd"));
    }

    /// ZZMI's importer splits one override over several INIs: the mesh INI binds
    /// the index buffer, the same-named section in the colour INI binds
    /// `Resource\ZZMI\Diffuse`. 3DMigoto merges them by `hash =`, so the preview
    /// must paint the mesh with that colour instead of the neutral material.
    #[test]
    fn a_hash_group_shares_its_colour_with_the_ini_that_draws_the_mesh() {
        let mesh = parser::split_lines(
            "[TextureOverrideBodyA]\r\n\
             hash = abc\r\n\
             ib = ResourceBodyAIB\r\n\
             drawindexed = 6, 0, 0\r\n\
             \r\n\
             [ResourceBodyAIB]\r\n\
             filename = BodyA.ib\r\n\
             format = DXGI_FORMAT_R16_UINT\r\n",
        );
        let colours = parser::split_lines(
            "[TextureOverrideBodyA]\r\n\
             hash = abc\r\n\
             Resource\\ZZMI\\Diffuse = ref ResourceBodyDiffuse\r\n\
             run = CommandList\\ZZMI\\SetTextures\r\n\
             \r\n\
             [ResourceBodyDiffuse]\r\n\
             filename = Body.dds\r\n",
        );

        let mut merged = harvest(&mesh, &state(&[]));
        merged.absorb(harvest(&colours, &state(&[])));
        merged.share_hash_colours();

        assert_eq!(
            merged.texture_for_index("ResourceBodyAIB"),
            Some("resourcebodydiffuse")
        );
        let ranges = merged.draws_for("ResourceBodyAIB").expect("ranges");
        assert!(ranges
            .iter()
            .all(|range| range.texture.as_deref() == Some("resourcebodydiffuse")));
    }

    /// A dump colours the game's own mesh under a condition only the game can
    /// answer (`if !$\SlotFix\is_outline_shader && vs != 8940.22`). The preview
    /// cannot evaluate it, so the colour is kept as a guess and used where a
    /// draw binds nothing else — without it the body renders with a sibling
    /// section's atlas, which samples the wrong sheet over the model.
    #[test]
    fn a_colour_under_an_unevaluable_condition_is_kept_as_a_guess() {
        let lines = parser::split_lines(
            "[TextureOverrideBodyA]\r\n\
             hash = abc\r\n\
             Resource\\ZZMI\\Diffuse = ref ResourceCaptured\r\n\
             ib = ResourceBodyAIB\r\n\
             drawindexed = 6, 0, 0\r\n\
             \r\n\
             [TextureOverrideBodyB]\r\n\
             hash = abc\r\n\
             if (!$\\SlotFix\\is_outline_shader) && (vs != 8940.22)\r\n\
             \tResource\\ZZMI\\Diffuse = ref ResourceCaptured\r\n\
             \tib = ResourceBodyAIB\r\n\
             \tdrawindexed = 6, 0, 0\r\n\
             endif\r\n",
        );

        let mut merged = harvest(&lines, &state(&[]));
        merged.share_hash_colours();

        // The group's colour reaches the index buffer either way: bound plainly
        // or guessed from the branch the game would take.
        assert_eq!(
            merged.texture_for_index("ResourceBodyAIB"),
            Some("resourcecaptured")
        );
    }

    /// The user's keys flip a value either directly (`$x = 0, 1`) or through a
    /// command list they run, and both count. A value only `[Present]` or a
    /// command list no key reaches writes is game state, not a control.
    #[test]
    fn keys_and_the_command_lists_they_run_declare_the_controls() {
        let lines = parser::split_lines(
            "[Constants]\r\n\
             global persist $dress = 0\r\n\
             global persist $bear = 0\r\n\
             \r\n\
             [KeyDress]\r\n\
             key = VK_1\r\n\
             type = cycle\r\n\
             $dress = 0, 1\r\n\
             run = CommandListCycle\r\n\
             \r\n\
             [CommandListCycle]\r\n\
             $sleeve = 1\r\n\
             $dress = 0\r\n\
             run = CommandListNested\r\n\
             \r\n\
             [CommandListNested]\r\n\
             $collar = 1\r\n\
             \r\n\
             [CommandListSetBear]\r\n\
             $bear = 1\r\n\
             \r\n\
             [Present]\r\n\
             post $mc_visible = 0\r\n",
        );

        let names = key_run_variables(&lines);
        assert!(names.contains("dress"), "{names:?}");
        // A command list the key runs, and one *that* list runs, both count.
        assert!(names.contains("sleeve"), "{names:?}");
        assert!(names.contains("collar"), "{names:?}");
        // No key reaches these: a game-state flag and the menu's own state.
        assert!(!names.contains("bear"), "{names:?}");
        assert!(!names.contains("mc_visible"), "{names:?}");
    }

    #[test]
    fn refuses_a_condition_nested_past_the_depth_bound() {
        let state = state(&[]);

        // `!` and `(` are the only shapes that recurse; a line of either used
        // to overflow the stack (confirmed: STATUS_STACK_OVERFLOW before this
        // bound existed).
        let deep_not = format!("{}1", "!".repeat(100_000));
        assert_eq!(evaluate(&deep_not, &state), Err(ConditionError::TooDeep));

        let deep_parens = format!("{}1{}", "(".repeat(100_000), ")".repeat(100_000));
        assert_eq!(evaluate(&deep_parens, &state), Err(ConditionError::TooDeep));

        // One level short of the bound still parses (62 negations of `1` = true).
        let under_bound = format!("{}1", "!".repeat(MAX_CONDITION_DEPTH - 2));
        assert_eq!(evaluate(&under_bound, &state), Ok(true));

        // Real nesting still parses.
        assert_eq!(evaluate("!(($a == 1 && $b == 0))", &state), Ok(true));
    }

    fn state(pairs: &[(&str, &str)]) -> ToggleState {
        let mut state = ToggleState::default();
        for (name, value) in pairs {
            state.insert(name.to_string(), value.to_string());
        }
        state
    }

    fn lines(text: &str) -> Vec<IniLine> {
        parser::split_lines(text)
    }

    #[test]
    fn harvests_instanced_and_ttl_transparent_draws_with_their_opacity() {
        // Dracaene's see-through dress draws through `drawindexedinstanced`
        // when opaque and through the TTLib transparency API (`$\TTL\alpha`,
        // `$\TTL\_1.._3`, `CommandList\TTL\Draw`, whose INI lives in `Core/`
        // and is not part of the mod) when enabled. Both must reach the
        // harvest with their range, and the alpha must reach the signature so
        // the transparency toggle is offered.
        let ini = lines(
            "[Constants]\r\n\
             global $transparency = 0\r\n\
             [TextureOverrideBody]\r\n\
             hash = aaaa0001\r\n\
             handling = skip\r\n\
             ib = ResourceBodyIB\r\n\
             Resource\\ZZMI\\Diffuse = ref ResourceBodyDiffuse\r\n\
             run = CommandListDrawDress\r\n\
             [CommandListDrawDress]\r\n\
             local $count = 0\r\n\
             local $first = 0\r\n\
             if $transparency == 0\r\n\
             \t$count = 6\r\n\
             \t$first = 12\r\n\
             \tdrawindexedinstanced = $count, 1, $first, 0, 0\r\n\
             else\r\n\
             \t$count = 6\r\n\
             \t$first = 12\r\n\
             \t$\\TTL\\alpha = 0.8\r\n\
             \t$\\TTL\\_1 = $count\r\n\
             \t$\\TTL\\_2 = $first\r\n\
             \t$\\TTL\\_3 = 0\r\n\
             \trun = CommandList\\TTL\\Draw\r\n\
             endif\r\n",
        );

        let opaque = harvest(&ini, &state(&[("transparency", "0")]));
        let ranges = opaque.draws_for("ResourceBodyIB").expect("ranges");
        assert_eq!(ranges.len(), 1, "{ranges:?}");
        assert_eq!((ranges[0].count, ranges[0].start, ranges[0].base_vertex), (6, 12, 0));
        assert_eq!(ranges[0].opacity, None);

        let translucent = harvest(&ini, &state(&[("transparency", "1")]));
        let ranges = translucent.draws_for("ResourceBodyIB").expect("ranges");
        assert_eq!(ranges.len(), 1, "{ranges:?}");
        assert_eq!((ranges[0].count, ranges[0].start, ranges[0].base_vertex), (6, 12, 0));
        assert_eq!(ranges[0].opacity, Some(0.8));
        assert_ne!(
            harvest_signature(&opaque),
            harvest_signature(&translucent),
            "opacity changes what the preview shows, so the toggle earns a control"
        );
    }

    #[test]
    fn instanced_draw_rejects_zero_instances_and_parses_the_real_argument_order() {
        // The second argument is InstanceCount, the third is StartIndex.
        let ini = lines(
            "[TextureOverrideBody]\r\n\
             ib = ResourceBodyIB\r\n\
             drawindexedinstanced = 6, 1, 30, 2, 0\r\n\
             drawindexedinstanced = 6, 0, 99, 0, 0\r\n",
        );
        let harvested = harvest(&ini, &ToggleState::default());
        let ranges = harvested.draws_for("ResourceBodyIB").expect("ranges");
        assert_eq!(ranges.len(), 1, "{ranges:?}");
        assert_eq!((ranges[0].count, ranges[0].start, ranges[0].base_vertex), (6, 30, 2));
    }

    #[test]
    fn carries_the_modding_studio_recolour_of_each_draw() {
        // Modding Studio wraps every object in a `CommandListMSColor_<id>` call.
        // Dress, Dress2 and Heels can share one atlas and differ only by the
        // pass, so the id has to travel with the draw itself.
        let ini = lines(
            "[CommandListMSColor_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa]\r\n\
             ResourceMSColorTarget = null\r\n\
             [TextureOverrideEldredaBodyA]\r\n\
             ib = ResourceEldredaBodyAIB\r\n\
             Resource\\ZZMI\\Diffuse = ref ResourceMSDiffuseDress\r\n\
             run = CommandListMSColor_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\r\n\
             drawindexed = 3, 0, 60000\r\n\
             Resource\\ZZMI\\Diffuse = ref ResourceMSDiffuseHeels\r\n\
             run = CommandListMSColor_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\r\n\
             drawindexed = 3, 0, 70000\r\n\
             Resource\\ZZMI\\Diffuse = ref ResourceMSDiffuseBody\r\n\
             drawindexed = 3, 0, 80000\r\n",
        );

        let harvest = harvest(&ini, &ToggleState::default());
        let ranges = harvest
            .draws
            .get("resourceeldredabodyaib")
            .expect("draw ranges");
        assert_eq!(ranges.len(), 3);
        assert_eq!(
            ranges[0].recolor.as_deref(),
            Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        );
        assert_eq!(
            ranges[1].recolor.as_deref(),
            Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")
        );
        // Binding the next diffuse starts a new material: the previous object's
        // recolour must not leak onto the body's own draw.
        assert_eq!(ranges[2].recolor, None);

        // Only the transform itself carries an id; the tool's menu, reset and
        // save siblings are ordinary command lists.
        assert_eq!(ms_color_id("commandlistmscolorstartup"), None);
        assert_eq!(
            ms_color_id("commandlistmscolor_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa_reset"),
            None
        );
    }

    #[test]
    fn collects_variables_used_in_conditions() {
        let ini = lines(
            "[CommandListBody]\r\n\
             if $swapkey == 1\r\n\
             \tvb0 = ResourceBodyAlt\r\n\
             elif $color != 0\r\n\
             \tvb0 = ResourceBodyTint\r\n\
             endif\r\n\
             [CommandListHair]\r\n\
             else if $hair == 2\r\n\
             \tvb0 = ResourceHairAlt\r\n\
             endif\r\n",
        );

        let names = condition_variables(&ini);
        assert!(names.contains("swapkey"));
        assert!(names.contains("color"));
        assert!(names.contains("hair"));
        // `ResourceBodyAlt` is a binding target, not a condition operand.
        assert!(!names.contains("resourcebodyalt"));
    }

    #[test]
    fn collects_numeric_candidate_values_from_assignments_and_comparisons() {
        let ini = lines(
            "[Constants]\r\n\
             global persist $swapkey = 0\r\n\
             global $mode = 2.0\r\n\
             [KeyToggle]\r\n\
             key = VK_1\r\n\
             type = toggle\r\n\
             $swapkey = 1\r\n\
             $swapkey = 2\r\n\
             $name = \"hair\"\r\n\
             [TextureOverrideBody]\r\n\
             if $swapkey == 3\r\n\
             \tvb0 = ResourceBodyPos3\r\n\
             endif\r\n",
        );

        assert_eq!(
            candidate_values(&ini, "swapkey"),
            ["0", "1", "2", "3"].iter().map(|v| v.to_string()).collect()
        );
        // Fractional and quoted values normalize; only numbers count.
        assert_eq!(
            candidate_values(&ini, "mode"),
            ["2".to_string()].into_iter().collect()
        );
        assert!(candidate_values(&ini, "name").is_empty());
    }

    #[test]
    fn only_key_sections_declare_toggle_variables() {
        let ini = lines(
            "[Constants]\r\n\
             global persist $shoes = 0\r\n\
             global persist $bear = 0\r\n\
             [KeyShoes]\r\n\
             key = VK_1\r\n\
             type = cycle\r\n\
             $shoes = 0, 1\r\n\
             [TextureOverrideBear]\r\n\
             if $bear == 1\r\n\
             \tvb0 = ResourceBear\r\n\
             endif\r\n\
             [KeyHair]\r\n\
             key = VK_2\r\n\
             type = cycle\r\n\
             $hair = 0, 1\r\n\
             $hair = 2\r\n",
        );

        let declared = key_toggle_variables(&ini);
        assert!(declared.contains("shoes"));
        assert!(declared.contains("hair"));
        // `[Constants]` persistence and a condition-only flag are not controls.
        assert!(!declared.contains("bear"));
    }

    #[test]
    fn self_toggled_variables_reads_the_slot_menu_idiom() {
        let ini = lines(
            "[Constants]\r\n\
             global persist $jacket = 1\r\n\
             global persist $pagecount = 3\r\n\
             global $bear = 0\r\n\
             [CommandListClickedSlot]\r\n\
             $jacket = 1 - $jacket\r\n\
             $pagecount = $pagecount + 0\r\n\
             $bear = 1\r\n\
             [CommandListDimensions]\r\n\
             $width = $pagecount + 1\r\n\
             $page = $pagecount + 1\r\n",
        );

        let driven = self_toggled_variables(&ini);
        assert!(driven.contains("jacket"));
        assert!(driven.contains("pagecount"));
        // Assigned from another variable's value, not from itself.
        assert!(!driven.contains("width"));
        // Assigned a literal: a flag the mod derives, not a control.
        assert!(!driven.contains("bear"));
        // `$page` must not match the `$pagecount` on the right-hand side: a
        // name is read whole, never as a prefix of a longer variable.
        assert!(!driven.contains("page"));
    }

    #[test]
    fn writes_a_persisted_toggle_in_the_loaders_namespace() {
        let key = user_config_key("Sunna RaceQueen", "resources\\Sunna.ini", None, "$jacket");
        assert_eq!(key, "$\\mods\\sunna racequeen\\resources\\sunna.ini\\jacket");

        let content = "; header\n[Constants]\n$\\mods\\other\\x.ini\\jacket = 1\n";
        let updated = write_user_value(&content, &key, "0").expect("changed");
        assert!(updated.contains("; header"), "keeps comments");
        assert!(
            updated.contains("$\\mods\\other\\x.ini\\jacket = 1"),
            "keeps another mod's value"
        );
        assert!(
            updated.contains(&format!("{key} = 0")),
            "adds the value under [Constants]"
        );

        // Writing the same value again is a no-op, so a save does not rewrite
        // the file for nothing.
        assert!(write_user_value(&updated, &key, "0").is_none());

        // An existing line is replaced in place, whatever its spacing.
        let again = write_user_value(&updated, &key, "1").expect("changed");
        assert!(again.contains(&format!("{key} = 1")));
        assert!(!again.contains(&format!("{key} = 0")));
    }

    #[test]
    fn a_declared_namespace_replaces_the_deployed_path_in_the_key() {
        // `Robin.ini` ships an author's absolute path as its namespace. The
        // loader keys its persisted variables under that name, so a value
        // written under the mod's deployed path reaches the game never.
        let ini = lines(
            "namespace = C:\\Drive\\MIHOYO\\Mods\\_BBB Project_by_LHQ70\\Robin_Tsukuyomi\r\n\
             \r\n\
             [Constants]\r\n\
             global persist $acc = 0\r\n",
        );
        assert_eq!(
            namespace_of(&ini).as_deref(),
            Some("C:\\Drive\\MIHOYO\\Mods\\_BBB Project_by_LHQ70\\Robin_Tsukuyomi")
        );
        assert_eq!(
            user_config_key("Robin_tsukuyomi", "Robin.ini", namespace_of(&ini).as_deref(), "$acc"),
            "$\\c:\\drive\\mihoyo\\mods\\_bbb project_by_lhq70\\robin_tsukuyomi\\acc"
        );

        // A mod without one keeps the deployed-path form.
        let plain = lines("[Constants]\r\nglobal persist $acc = 0\r\n");
        assert_eq!(namespace_of(&plain), None);
        assert_eq!(
            user_config_key("Robin_tsukuyomi", "Robin.ini", namespace_of(&plain).as_deref(), "$acc"),
            "$\\mods\\robin_tsukuyomi\\robin.ini\\acc"
        );
    }

    #[test]
    fn finds_the_ini_that_declares_a_constant() {
        let declaring = lines(
            "[Constants]\r\n\
             global persist $jacket = 1\r\n",
        );
        let other = lines(
            "[Constants]\r\n\
             global persist $hat = 0\r\n",
        );
        assert!(declares_constant(&declaring, "jacket"));
        assert!(declares_constant(&declaring, "$Jacket"));
        assert!(!declares_constant(&other, "jacket"));
    }

    #[test]
    fn harvest_signature_tracks_which_variant_is_drawn() {
        let ini = lines(
            "[TextureOverrideBody]\r\n\
             hash = abc\r\n\
             if $swapkey == 0\r\n\
             \tvb0 = ResourceBodyBase\r\n\
             \tib = ResourceBodyBaseIB\r\n\
             \tdrawindexed = 30, 0, 0\r\n\
             else\r\n\
             \tvb0 = ResourceBodyAlt\r\n\
             \tib = ResourceBodyAltIB\r\n\
             \tdrawindexed = 60, 0, 0\r\n\
             endif\r\n",
        );

        let base = harvest(&ini, &state(&[("swapkey", "0")]));
        let alt = harvest(&ini, &state(&[("swapkey", "1")]));
        assert_ne!(harvest_signature(&base), harvest_signature(&alt));

        // A variable nothing on screen depends on leaves the fingerprint alone.
        let other = harvest(&ini, &state(&[("swapkey", "0"), ("unused", "1")]));
        assert_eq!(harvest_signature(&base), harvest_signature(&other));
    }

    #[test]
    fn collects_comma_separated_option_lists() {
        let ini = lines(
            "[KeyCycle]\r\n\
             key = VK_1\r\n\
             type = cycle\r\n\
             $swapkey = 0, 1, 2\r\n",
        );

        assert_eq!(
            candidate_values(&ini, "swapkey"),
            ["0", "1", "2"].iter().map(|v| v.to_string()).collect()
        );
    }

    #[test]
    fn harvest_signature_ignores_data_map_only_changes() {
        let ini = lines(
            "[TextureOverrideBody]\r\n\
             hash = abc\r\n\
             vb0 = ResourceBodyPosition\r\n\
             ps-t0 = ResourceBodyDiffuse\r\n\
             if $glow == 1\r\n\
             \tps-t9 = ResourceBodyNormalMap\r\n\
             endif\r\n",
        );

        let base = harvest(&ini, &state(&[("glow", "0")]));
        let glow = harvest(&ini, &state(&[("glow", "1")]));
        // The normal map is bound on an active path but never rendered.
        assert!(glow.active.contains("resourcebodynormalmap"));
        assert_eq!(harvest_signature(&base), harvest_signature(&glow));
    }

    #[test]
    fn harvest_signature_tracks_a_colour_map_swap() {
        let ini = lines(
            "[TextureOverrideBody]\r\n\
             hash = abc\r\n\
             vb0 = ResourceBodyPosition\r\n\
             if $color == 0\r\n\
             \tps-t0 = ResourceBodyDiffuseA\r\n\
             else\r\n\
             \tps-t0 = ResourceBodyDiffuseB\r\n\
             endif\r\n",
        );

        let a = harvest(&ini, &state(&[("color", "0")]));
        let b = harvest(&ini, &state(&[("color", "1")]));
        assert_ne!(harvest_signature(&a), harvest_signature(&b));
    }

    #[test]
    fn set_overrides_any_existing_value() {
        let mut state = state(&[("swapkey", "0")]);
        state.set("SwapKey", "2");
        assert_eq!(state.value("swapkey"), Some("2"));
    }

    #[test]
    fn evaluates_simple_comparisons() {
        let saved = state(&[("swapkey", "1")]);

        assert_eq!(evaluate("$swapkey == 1", &saved), Ok(true));
        assert_eq!(evaluate("$swapkey != 1", &saved), Ok(false));
        assert_eq!(evaluate("$swapkey", &saved), Ok(true));
        // A variable with no saved value defaults to off (0).
        assert_eq!(evaluate("$missing == 1", &saved), Ok(false));
        // A bare name nothing defines stays undecided.
        assert_eq!(
            evaluate("DRAW_TYPE == 1", &saved),
            Err(ConditionError::Undecided)
        );
        // The same comparison decides once the state carries the system value,
        // which is how a dump's `if DRAW_TYPE == 1` branch is picked.
        let seeded = state(&[("draw_type", "1")]);
        assert_eq!(evaluate("DRAW_TYPE == 1", &seeded), Ok(true));
        assert_eq!(evaluate("DRAW_TYPE == 2 || DRAW_TYPE == 4", &seeded), Ok(false));
    }

    #[test]
    fn evaluates_boolean_operators() {
        let state = state(&[("a", "1"), ("b", "0")]);

        assert_eq!(evaluate("$a == 1 && $b == 0", &state), Ok(true));
        assert_eq!(evaluate("$a == 2 || $b == 0", &state), Ok(true));
        assert_eq!(evaluate("$a == 1 && $b == 1", &state), Ok(false));
        assert_eq!(evaluate("!$b", &state), Ok(true));
        assert_eq!(evaluate("($a == 1) != ($b == 1)", &state), Ok(true));
        assert_eq!(evaluate("($a == 1) != ($a == 1)", &state), Ok(false));
        assert_eq!(
            evaluate("($b < 1 && (($a == 1) != ($a == 1))) || ($a == 1)", &state),
            Ok(true)
        );
    }

    #[test]
    fn replays_present_derived_toggles() {
        // A menu-driven mod: the persistent selectors have defaults, but the
        // `drawindexed` guards are only set by `[Present]`.
        let ini = lines(
            "[Constants]\r\n\
             global persist $outfit = 1\r\n\
             global persist $sleeves = 0\r\n\
             global persist $sleeves_on = 0\r\n\
             global persist $sleeves_off = 0\r\n\
             \r\n\
             [Present]\r\n\
             if $outfit == 1\r\n\
             \t$sleeves_on = 1\r\n\
             \t$sleeves_off = 0\r\n\
             elif $outfit == 2\r\n\
             \t$sleeves_on = 0\r\n\
             \t$sleeves_off = 1\r\n\
             endif\r\n\
             if $sleeves == 0\r\n\
             \t$sleeves_on = 0\r\n\
             endif\r\n\
             $dt = time - $ts\r\n\
             post $outfit = 0\r\n\
             \r\n\
             [TextureOverrideBody]\r\n\
             hash = abc\r\n\
             ib = ResourceBody\r\n\
             drawindexed = 3, 0, 0\r\n\
             if $sleeves_off == 1\r\n\
             \tdrawindexed = 6, 3, 0\r\n\
             endif\r\n",
        );

        let mut state = ToggleState::default();
        collect_defaults(&ini, &mut state);
        apply_present_assignments(&ini, &mut state);

        assert_eq!(state.value("sleeves_on"), Some("0"));
        assert_eq!(state.value("sleeves_off"), Some("0"));
        // `post` writes happen after the frame; they must not leak in.
        assert_eq!(state.value("outfit"), Some("1"));
        // Time arithmetic is not guessed.
        assert_eq!(state.value("dt"), None);

        let harvested = harvest(&ini, &state);
        let ranges = harvested.draws_for("resourcebody").expect("draw ranges");
        assert_eq!(ranges.len(), 1);
        assert_eq!(ranges[0].count, 3);
    }

    #[test]
    fn replays_present_time_gated_mirror_helpers() {
        // Lindverne Silver Tide shape: `[Present]` gates its state-mirror
        // helper with `$active_flag = time - $ts < 0.35`, and the helper mirrors
        // persisted `$user_toggle` into draw-time `$draw_guard` inside
        // `if ($fade < 1 && (($prev == 1) != ($draw_guard == 1))) || ($draw_guard == 1)`.
        let ini = lines(
            "[Constants]\r\n\
             global persist $outfit = 1\r\n\
             global $fade = 1\r\n\
             global $prev = 1\r\n\
             global $draw_guard = 1\r\n\
             global $init = 0\r\n\
             global $ts = -10\r\n\
             global $active_flag = 0\r\n\
             \r\n\
             [Present]\r\n\
             $active_flag = time - $ts < 0.35\r\n\
             if $active_flag\r\n\
             \trun = CommandListMirror\r\n\
             endif\r\n\
             \r\n\
             [CommandListMirror]\r\n\
             if !$init\r\n\
             \t$prev = $outfit\r\n\
             \t$draw_guard = $outfit\r\n\
             endif\r\n\
             $init = 1\r\n\
             \r\n\
             [TextureOverrideBody]\r\n\
             hash = abc\r\n\
             ib = ResourceBody\r\n\
             if ($fade < 1 && (($prev == 1) != ($draw_guard == 1))) || ($draw_guard == 1)\r\n\
             \tdrawindexed = 6, 0, 0\r\n\
             endif\r\n",
        );

        let mut base = ToggleState::default();
        collect_defaults(&ini, &mut base);

        let mut off = base.clone();
        off.set("outfit", "0");
        apply_present_assignments(&ini, &mut off);
        assert_eq!(off.value("draw_guard"), Some("0"));
        let harvested = harvest(&ini, &off);
        assert!(harvested.draws_for("resourcebody").is_some_and(|r| r.is_empty()));

        let mut on = base;
        on.set("outfit", "1");
        apply_present_assignments(&ini, &mut on);
        assert_eq!(on.value("draw_guard"), Some("1"));
        let harvested = harvest(&ini, &on);
        assert_eq!(harvested.draws_for("resourcebody").map(|r| r.len()), Some(1));
    }

    #[test]
    fn hides_resources_only_bound_in_false_branches() {
        let state = state(&[("swapkey", "0")]);
        let ini = lines(
            "[TextureOverrideBody]\r\n\
             hash = abc\r\n\
             vb0 = ResourceBodyBase\r\n\
             ps-t0 = ResourceBodyBaseDiffuse\r\n\
             if $swapkey == 1\r\n\
             \tvb0 = ResourceBodyAlt\r\n\
             \tps-t0 = ResourceBodyAltDiffuse\r\n\
             endif\r\n",
        );

        let harvest = harvest(&ini, &state);
        assert!(harvest.active.contains("resourcebodybase"));
        assert!(harvest.inactive.contains("resourcebodyalt"));
        assert!(harvest.hides("ResourceBodyAlt"));
        assert!(!harvest.hides("ResourceBodyBase"));
        assert_eq!(
            harvest.texture_for("ResourceBodyBase"),
            Some("resourcebodybasediffuse")
        );
    }

    #[test]
    fn evaluates_else_if_chains() {
        let state = state(&[("swapvar", "3")]);
        let ini = lines(
            "[CommandListPosition]\r\n\
             if $swapvar == 0\r\n\
             \tvb0 = ResourceBodyPos0\r\n\
             else if $swapvar == 1\r\n\
             \tvb0 = ResourceBodyPos1\r\n\
             else if $swapvar == 3\r\n\
             \tvb0 = ResourceBodyPos3\r\n\
             else\r\n\
             \tvb0 = ResourceBodyPosElse\r\n\
             endif\r\n",
        );

        let harvest = harvest(&ini, &state);
        assert!(harvest.active.contains("resourcebodypos3"));
        assert!(harvest.hides("ResourceBodyPos0"));
        assert!(harvest.hides("ResourceBodyPos1"));
        // The tail `else` is never reached because the third branch matched.
        assert!(!harvest.active.contains("resourcebodyposelse"));
    }

    #[test]
    fn keeps_parts_when_the_variant_condition_is_unevaluable() {
        let state = state(&[("swapkey", "0")]);
        let ini = lines(
            "[TextureOverrideBody]\r\n\
             hash = abc\r\n\
             if DRAW_TYPE == 2\r\n\
             \tvb1 = ResourceBodyTexcoord\r\n\
             elif DRAW_TYPE == 1\r\n\
             \tvb0 = ResourceBodyAlt\r\n\
             endif\r\n",
        );

        let harvest = harvest(&ini, &state);
        // `DRAW_TYPE` is a system value: the branch is unknown, so the
        // bindings sit in `inactive` but are never excluded.
        assert!(harvest.inactive.contains("resourcebodyalt"));
        assert!(!harvest.excluded.contains("resourcebodyalt"));
        assert!(!harvest.hides("ResourceBodyAlt"));
    }

    #[test]
    fn links_index_sections_to_the_resolved_diffuse() {
        let state = state(&[("color", "0")]);
        let ini = lines(
            "[CommandListBodyDiffuse]\r\n\
             if $color == 0\r\n\
             \tResource\\ZZMI\\Diffuse = ref ResourceBody.Base\r\n\
             endif\r\n\
             [TextureOverrideBodyA]\r\n\
             hash = abc\r\n\
             ib = ResourceBodyAIB\r\n\
             run = CommandListBodyDiffuse\r\n",
        );

        let harvest = harvest(&ini, &state);
        assert!(harvest.links.contains(&(
            "resourcebodyaib".to_string(),
            "resourcebody.base".to_string()
        )));
    }

    #[test]
    fn resolves_the_zzmi_short_diffuse_alias() {
        let ini = lines(
            "[TextureOverrideBellelegsA]\r\n\
             ib = ResourceBellelegsAIB\r\n\
             Resource\\ZZMI\\D = ref ResourceBellebodyADiffuse\r\n\
             run = CommandListBellelegsdraw\r\n\
             [CommandListBellelegsdraw]\r\n\
             drawindexed = 3, 0, 0\r\n",
        );

        let harvest = harvest(&ini, &ToggleState::default());
        assert_eq!(
            harvest.texture_for_index("ResourceBellelegsAIB"),
            Some("resourcebellebodyadiffuse")
        );
    }

    #[test]
    fn treats_a_null_placeholder_as_no_colour() {
        // Ye binds a 1×1 `ResourceNullTexture` to the unused `ps-t9` glow slot in
        // the mesh INI while the same section name gets its real diffuse from the
        // texture-only INI. The placeholder must not be recorded, or it would
        // overwrite the good diffuse when the two harvests are merged.
        let texture_only = lines(
            "[TextureOverride马尾A]\r\n\
             Resource\\ZZMI\\Diffuse = ref ResourceDiffuseB\r\n",
        );
        let mesh = lines(
            "[TextureOverride马尾A]\r\n\
             ib = Resource马尾AIB\r\n\
             ps-t9 = ResourceNullTexture\r\n\
             drawindexed = 3, 0, 0\r\n",
        );

        let mut merged = harvest(&texture_only, &ToggleState::default());
        merged.absorb(harvest(&mesh, &ToggleState::default()));

        assert_eq!(
            merged
                .named_textures
                .get("textureoverride马尾a")
                .map(String::as_str),
            Some("resourcediffuseb")
        );
        // A lone placeholder never becomes an index colour either.
        assert_eq!(merged.texture_for_index("Resource马尾AIB"), None);
    }

    #[test]
    fn records_the_section_that_supplied_each_index_colour_map() {
        let ini = lines(
            "[TextureOverride981]\r\n\
             ib = Resource981AIB\r\n\
             drawindexed = 3, 0, 0\r\n\
             [TextureOverrideD800]\r\n\
             vb0 = ResourceD800Position\r\n\
             ib = ResourceD800AIB\r\n\
             ps-t0 = ResourceD800Diffuse\r\n\
             drawindexed = 3, 0, 0\r\n",
        );

        let harvest = harvest(&ini, &ToggleState::default());
        assert_eq!(
            harvest.texture_for_index("ResourceD800AIB"),
            Some("resourced800diffuse")
        );
        assert_eq!(
            harvest
                .index_texture_section
                .get("resourced800aib")
                .map(String::as_str),
            Some("textureoverrided800")
        );
        // A section with no texture binding must not claim one.
        assert_eq!(harvest.texture_for_index("Resource981AIB"), None);
    }

    #[test]
    fn picks_the_last_colour_binding_on_any_texture_slot() {
        let ini = lines(
            // Seed binds its diffuse on `ps-t3` and rebinds it per sub-draw;
            // the final active binding is the colour the game paints with.
            "[TextureOverrideSeedBody]\r\n\
             ib = ResourceSeedBodyIB\r\n\
             ps-t3 = ResourceSeedSwimsuit3\r\n\
             ps-t3 = ResourceSeedSwimsuit4\r\n\
             ps-t4 = ResourceSeedBodyNormal\r\n\
             ps-t5 = ResourceSeedBodyLight\r\n\
             drawindexed = 3, 0, 0\r\n\
             [TextureOverrideSeedHair]\r\n\
             ib = ResourceSeedHairIB\r\n\
             ps-t4 = ResourceSeedHairNormal\r\n\
             ps-t5 = ResourceSeedHairLight\r\n\
             drawindexed = 3, 0, 0\r\n",
        );

        let harvest = harvest(&ini, &ToggleState::default());
        assert_eq!(
            harvest.texture_for_index("ResourceSeedBodyIB"),
            Some("resourceseedswimsuit4")
        );
        // A lone data map is never a colour source.
        assert_eq!(harvest.texture_for_index("ResourceSeedHairIB"), None);
    }

    /// Coolnny names its material map `ResourceBodyMaterial` (no `Map`
    /// suffix) and binds all four maps of a sub-draw on `ps-t[Filter…]` slots.
    /// Counting the material map as the colour painted every part with it.
    #[test]
    fn a_material_map_without_the_map_suffix_is_not_a_colour() {
        let ini = lines(
            "[TextureOverrideDracaeneDressB]\r\n\
             ib = ResourceDracaeneDressBIB\r\n\
             ps-t[FilterDracaeneDressBDiffuse] = ref ResourceBodyDiffuse\r\n\
             ps-t[FilterDracaeneDressBNormalMap] = ref ResourceBodyNormal\r\n\
             ps-t[FilterDracaeneDressBLightMap] = ref ResourceBodyLight\r\n\
             ps-t[FilterDracaeneDressBMaterialMap] = ref ResourceBodyMaterial\r\n\
             drawindexed = 3, 0, 0\r\n",
        );

        let harvest = harvest(&ini, &ToggleState::default());
        assert_eq!(
            harvest.texture_for_index("ResourceDracaeneDressBIB"),
            Some("resourcebodydiffuse")
        );
    }

    /// A colour sheet whose name also says "material" stays colour: only the
    /// kind word decides, which is what keeps `ResourceBodyMaterial` a data map
    /// while `ResourceBodyMaterialDiffuse` remains the sheet.
    #[test]
    fn a_colour_sheet_named_after_material_stays_colour() {
        let ini = lines(
            "[TextureOverrideSheet]\r\n\
             ib = ResourceSheetIB\r\n\
             ps-t2 = ResourceBodyMaterialDiffuse\r\n\
             drawindexed = 3, 0, 0\r\n",
        );

        let harvest = harvest(&ini, &ToggleState::default());
        assert_eq!(
            harvest.texture_for_index("ResourceSheetIB"),
            Some("resourcebodymaterialdiffuse")
        );
    }

    #[test]
    fn records_the_colour_map_bound_at_each_draw() {
        // A merged mod draws the third-party hair, then switches to a captured
        // game texture for the cape draw, then switches back. Each range must
        // carry the texture that was bound when it was submitted.
        let ini = lines(
            "[TextureOverrideHair]\r\n\
             ib = ResourceHairAIB\r\n\
             Resource\\ZZMI\\Diffuse = ref ResourceHairDiffuse\r\n\
             drawindexed = 100, 0, 0\r\n\
             Resource\\ZZMI\\Diffuse = ref ResourceOGHairDiffuse\r\n\
             drawindexed = 50, 100, 0\r\n\
             Resource\\ZZMI\\Diffuse = ref ResourceHairDiffuse\r\n\
             drawindexed = 25, 150, 0\r\n",
        );

        let harvest = harvest(&ini, &ToggleState::default());
        let ranges = harvest.draws_for("ResourceHairAIB").expect("ranges");
        assert_eq!(ranges.len(), 3);
        assert_eq!(ranges[0].texture.as_deref(), Some("resourcehairdiffuse"));
        assert_eq!(ranges[1].texture.as_deref(), Some("resourceoghairdiffuse"));
        assert_eq!(ranges[2].texture.as_deref(), Some("resourcehairdiffuse"));
    }

    #[test]
    fn records_the_ps_t3_colour_bound_at_each_draw() {
        // Seed swaps `ps-t3` between sub-draws: the scooter is painted with
        // `che.dds`, then the body with `body.dds`. Each range must keep the
        // map that was bound when it was submitted instead of inheriting the
        // section's final binding.
        let ini = lines(
            "[TextureOverrideVehicle]\r\n\
             ib = ResourceVehicleIB\r\n\
             ps-t3 = ResourceCheDiffuse\r\n\
             drawindexed = 19425, 561612, 0\r\n\
             ps-t3 = ResourceBodyDiffuse\r\n\
             ps-t4 = ResourceBodyNormal\r\n\
             drawindexed = 503742, 0, 0\r\n\
             drawindexed = 57870, 503742, 0\r\n",
        );

        let harvest = harvest(&ini, &ToggleState::default());
        let ranges = harvest.draws_for("ResourceVehicleIB").expect("ranges");
        assert_eq!(ranges.len(), 3);
        assert_eq!(ranges[0].texture.as_deref(), Some("resourcechediffuse"));
        assert_eq!(ranges[1].texture.as_deref(), Some("resourcebodydiffuse"));
        assert_eq!(ranges[2].texture.as_deref(), Some("resourcebodydiffuse"));
    }

    #[test]
    fn follows_run_targets_without_a_commandlist_prefix() {
        // Seed submits its cloth ranges from `CustomShaderTransparency_*`
        // sections. Only accepting `CommandList*` targets silently dropped
        // every outfit draw while keeping the body's skin draws.
        let ini = lines(
            "[TextureOverrideBody]\r\n\
             ib = ResourceBodyIB\r\n\
             ps-t3 = ResourceBodyDiffuse\r\n\
             drawindexed = 3, 0, 0\r\n\
             run = CustomShaderTransparency_14\r\n\
             [CustomShaderTransparency_14]\r\n\
             blend = ADD BLEND_FACTOR INV_BLEND_FACTOR\r\n\
             handling = skip\r\n\
             drawindexed = 25884, 973287, 0\r\n",
        );

        let harvest = harvest(&ini, &ToggleState::default());
        let ranges = harvest.draws_for("ResourceBodyIB").expect("ranges");
        assert!(ranges
            .iter()
            .any(|range| range.count == 25884 && range.start == 973287));
    }

    #[test]
    fn collects_draw_ranges_from_active_drawindexed_lines() {
        let state = state(&[("apron", "0"), ("leotard", "1")]);
        let ini = lines(
            "[TextureOverrideTop]\r\n\
             hash = abc\r\n\
             ib = ResourceTopIB\r\n\
             if $apron == 0\r\n\
             \tdrawindexed = 7173, 0, 0\r\n\
             endif\r\n\
             if $leotard == 0\r\n\
             \tdrawindexed = 42390, 57801, 0\r\n\
             endif\r\n",
        );

        let harvest = harvest(&ini, &state);
        let ranges = harvest.draws_for("ResourceTopIB").expect("ranges");
        assert_eq!(
            ranges
                .iter()
                .map(|range| (range.count, range.start))
                .collect::<Vec<_>>(),
            vec![(7173, 0)]
        );
        assert_eq!(ranges[0].source_hash.as_deref(), Some("abc"));
    }

    #[test]
    fn an_ib_whose_draws_are_all_disabled_has_no_ranges() {
        let state = state(&[("apron", "0")]);
        let ini = lines(
            "[TextureOverrideTop]\r\n\
             hash = abc\r\n\
             ib = ResourceTopIB\r\n\
             if $apron == 1\r\n\
             \tdrawindexed = 7173, 0, 0\r\n\
             endif\r\n",
        );

        let harvest = harvest(&ini, &state);
        // Explicitly empty, not `None`: `None` means "no drawindexed at all,
        // draw the whole buffer", which would show the disabled variant.
        assert_eq!(harvest.draws_for("ResourceTopIB"), Some(&[][..]));
    }

    #[test]
    fn reads_resource_names_with_transfer_prefixes() {
        assert_eq!(
            resource_name("ref ResourceBody.Base"),
            Some("resourcebody.base".to_string())
        );
        assert_eq!(
            resource_name("copy ResourceTop.Position"),
            Some("resourcetop.position".to_string())
        );
        assert_eq!(
            resource_name("ResourcePlain"),
            Some("resourceplain".to_string())
        );
        assert_eq!(resource_name("null"), None);
    }

    #[test]
    fn reads_saved_values_from_the_user_config_namespace() {
        let dir = std::env::temp_dir().join(format!("zzmm-toggle-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");

        std::fs::write(
            dir.join("d3dx_user.ini"),
            "; AUTOMATICALLY GENERATED FILE\r\n[Constants]\r\n\
             $\\mods\\ellen swimsuit\\mod.ini\\swapkey = 2\r\n\
             $\\mods\\other mod\\mod.ini\\swapkey = 0\r\n",
        )
        .expect("write user config");

        let state = read_toggle_state(&[dir.clone()], "Ellen Swimsuit", &[]);
        assert!(state.from_user_config);
        assert_eq!(state.value("swapkey"), Some("2"));

        // A value keyed under the mod's declared namespace is this mod's, even
        // though the folder name never appears in the key.
        std::fs::write(
            dir.join("d3dx_user.ini"),
            "; AUTOMATICALLY GENERATED FILE\r\n[Constants]\r\n\
             $\\c:\\drive\\mihoyo\\mods\\_bbb project_by_lhq70\\robin_tsukuyomi\\acc = 1\r\n\
             $\\some other namespace\\acc = 3\r\n",
        )
        .expect("write user config");
        let state = read_toggle_state(
            &[dir.clone()],
            "Robin_tsukuyomi",
            &["C:\\Drive\\MIHOYO\\Mods\\_BBB Project_by_LHQ70\\Robin_Tsukuyomi".to_string()],
        );
        assert_eq!(state.value("acc"), Some("1"));

        // A folder name that is a prefix of another mod's folder must not
        // adopt the longer folder's saved values (`EllenMod` vs `EllenMod_merge`).
        std::fs::write(
            dir.join("d3dx_user.ini"),
            "; AUTOMATICALLY GENERATED FILE\r\n[Constants]\r\n\
             $\\mods\\ellenmod_merge\\merged.ini\\swapvar = 1\r\n",
        )
        .expect("write user config");
        let state = read_toggle_state(&[dir.clone()], "EllenMod", &[]);
        assert!(!state.from_user_config);
        assert_eq!(state.value("swapvar"), None);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn marks_a_non_persist_constant_with_persist_in_place() {
        let content = "; header\r\n[Constants]\r\n\
             \tglobal $hide_top = 0\r\n\
             \x20\x20global   $VEIL = 1 ; comment\r\n\
             \x20\x20global persist $hat = 0\r\n\
             \r\n\
             [TextureOverrideBody]\r\n\
             if $veil == 1\r\n\
             \x20\x20$veil = 0\r\n\
             endif\r\n";
        let patched = ensure_persist_constant(content, "hide_top").expect("patched");
        assert!(
            patched.contains("\tglobal persist $hide_top = 0"),
            "{patched}"
        );
        assert!(
            patched.contains("  global   $VEIL = 1 ; comment"),
            "other declarations and comments survive: {patched}"
        );

        let patched = ensure_persist_constant(&patched, "$VEIL").expect("patched veil");
        assert!(
            patched.contains("  global   persist $VEIL = 1 ; comment"),
            "{patched}"
        );

        // Already persistent (whatever the name's case): no rewrite.
        assert!(ensure_persist_constant(&patched, "hide_top").is_none());
        assert!(ensure_persist_constant(&patched, "Veil").is_none());
        assert!(ensure_persist_constant(&patched, "hat").is_none());

        // A variable not declared in [Constants] is never touched.
        assert!(ensure_persist_constant(content, "missing").is_none());
        assert!(
            ensure_persist_constant(
                "[Constants]\n[TextureOverrideBody]\n  $flag = 1\n",
                "flag"
            )
            .is_none()
        );

        // CRLF and the trailing newline survive the edit.
        assert!(patched.contains("\r\n"));
        assert!(patched.ends_with("\r\n"));
    }

    #[test]
    fn tracks_bound_resources_and_clears_null_index_slots() {
        let ini = lines(
            "[TextureOverrideBody]\r\n\
             vb0 = ResourceBodyPosition\r\n\
             ib = ResourceBodyAIB\r\n\
             drawindexed = 3, 0, 0\r\n\
             ib = null\r\n\
             drawindexed = 3, 0, 0\r\n\
             ib = ResourceBodyBIB\r\n\
             drawindexed = 3, 0, 0\r\n",
        );

        let harvest = harvest(&ini, &ToggleState::default());

        // A resource on any binding line is "bound"; a declared-only resource
        // would be absent.
        assert!(harvest.bound_positions.contains("resourcebodyposition"));
        assert!(harvest.bound_indices.contains("resourcebodyaib"));
        assert!(harvest.bound_indices.contains("resourcebodybib"));
        assert!(harvest.cleared.contains("ib"));

        // The draw between `ib = null` and the next binding belongs to no IB,
        // so it must not clone BodyAIB's ranges.
        for index in ["ResourceBodyAIB", "ResourceBodyBIB"] {
            let ranges = harvest.draws_for(index).expect("ranges");
            assert_eq!(
                ranges
                    .iter()
                    .map(|range| (range.count, range.start))
                    .collect::<Vec<_>>(),
                vec![(3, 0)]
            );
        }
    }

    #[test]
    fn omits_only_commented_draws_whose_hash_is_skipped() {
        // S11 shape: the replacement draws for B and C are commented out and
        // the shared hash sets `handling = skip`, so the game draws only A.
        let skipped = lines(
            "[TextureOverrideBodyIB]\r\n\
             hash = abc\r\n\
             handling = skip\r\n\
             \r\n\
             [TextureOverrideBodyA]\r\n\
             hash = abc\r\n\
             ib = ResourceBodyAIB\r\n\
             drawindexed = 3, 0, 0\r\n\
             \r\n\
             [TextureOverrideBodyB]\r\n\
             hash = abc\r\n\
             ib = ResourceBodyBIB\r\n\
             ; drawindexed = 9123, 0, 0\r\n",
        );
        let skipped_harvest = harvest(&skipped, &ToggleState::default());
        assert!(skipped_harvest.omits_index_draw("ResourceBodyBIB"));
        // A live draw is never an omission, commented or not.
        assert!(!skipped_harvest.omits_index_draw("ResourceBodyAIB"));
        assert!(skipped_harvest
            .disabled_draw_sections
            .contains_key("resourcebodybib"));

        // `#` is a comment prefix too; it must disable the draw the same way.
        let hash_comment = lines(
            "[TextureOverrideBodyIB]\r\n\
             hash = abc\r\n\
             handling = skip\r\n\
             \r\n\
             [TextureOverrideBodyB]\r\n\
             hash = abc\r\n\
             ib = ResourceBodyBIB\r\n\
             # drawindexed = 9123, 0, 0\r\n",
        );
        let hash_comment_harvest = harvest(&hash_comment, &ToggleState::default());
        assert!(hash_comment_harvest.omits_index_draw("ResourceBodyBIB"));

        // Without `handling = skip` the game still submits the draw, so a
        // commented line keeps the whole-buffer fallback.
        let not_skipped = lines(
            "[TextureOverrideBodyIB]\r\n\
             hash = abc\r\n\
             \r\n\
             [TextureOverrideBodyB]\r\n\
             hash = abc\r\n\
             ib = ResourceBodyBIB\r\n\
             ; drawindexed = 9123, 0, 0\r\n",
        );
        let not_skipped_harvest = harvest(&not_skipped, &ToggleState::default());
        assert!(!not_skipped_harvest.omits_index_draw("ResourceBodyBIB"));

        // `drawindexed = auto` redraws the whole bound buffer, so the group
        // does submit the part even though its hash is skipped.
        let auto = lines(
            "[TextureOverrideBodyIB]\r\n\
             hash = abc\r\n\
             handling = skip\r\n\
             drawindexed = auto\r\n\
             \r\n\
             [TextureOverrideBodyB]\r\n\
             hash = abc\r\n\
             ib = ResourceBodyBIB\r\n\
             ; drawindexed = 9123, 0, 0\r\n",
        );
        let auto_harvest = harvest(&auto, &ToggleState::default());
        assert!(!auto_harvest.omits_index_draw("ResourceBodyBIB"));

        // A skipped hash with no commented draw at all fails open.
        let no_comment = lines(
            "[TextureOverrideBodyIB]\r\n\
             hash = abc\r\n\
             handling = skip\r\n\
             \r\n\
             [TextureOverrideBodyB]\r\n\
             hash = abc\r\n\
             ib = ResourceBodyBIB\r\n",
        );
        let no_comment_harvest = harvest(&no_comment, &ToggleState::default());
        assert!(!no_comment_harvest.omits_index_draw("ResourceBodyBIB"));

        // A `handling = skip` inside a branch the saved state does not take
        // leaves the original draw in place, so the part is kept.
        let conditional = lines(
            "[TextureOverrideBodyIB]\r\n\
             hash = abc\r\n\
             if $hide == 1\r\n\
             handling = skip\r\n\
             endif\r\n\
             \r\n\
             [TextureOverrideBodyB]\r\n\
             hash = abc\r\n\
             ib = ResourceBodyBIB\r\n\
             ; drawindexed = 9123, 0, 0\r\n",
        );
        let state = state(&[("hide", "0")]);
        let conditional_harvest = harvest(&conditional, &state);
        assert!(!conditional_harvest.omits_index_draw("ResourceBodyBIB"));
    }

    #[test]
    fn matches_bound_aliases_by_component_core() {
        let bound: HashSet<String> = ["resourceoutfitvb".to_string()].into_iter().collect();
        assert!(binds_like(&bound, "ResourceOutfitPosition"));
        assert!(!binds_like(&bound, "ResourceHairPosition"));

        // An unparseable alias fails open so no part is ever lost.
        let unparseable: HashSet<String> =
            ["resourceposition981".to_string()].into_iter().collect();
        assert!(binds_like(&unparseable, "Resource981"));
    }

    #[test]
    fn resolves_diffuse_slots_for_other_importers() {
        let ini = lines(
            "[TextureOverrideWWMI]\r\n\
             hash = abc\r\n\
             ib = ResourceBodyIB\r\n\
             Resource\\WWMI\\Diffuse = ref ResourceBodyDiffuse\r\n\
             drawindexed = 30, 0, 0\r\n",
        );
        let harvested = harvest(&ini, &ToggleState::default());
        assert_eq!(
            harvested.texture_for_index("ResourceBodyIB"),
            Some("resourcebodydiffuse")
        );
    }

    #[test]
    fn resolves_section_variable_arguments_in_drawindexed() {
        // Modding Studio opacity rewrites `drawindexed = N, S, 0` into
        // `$ms_opacity_count = N` / `$ms_opacity_first = S` / `drawindexed = $ms_opacity_count, $ms_opacity_first, 0`.
        // Inactive branches must not overwrite the variables, and `post $...`
        // must not mutate state while the section runs.
        let ini = lines(
            "[Constants]\r\n\
             global $ms_opacity_count = 0\r\n\
             global $ms_opacity_first = 0\r\n\
             global $toggle = 0\r\n\
             \r\n\
             [CommandListSetSecond]\r\n\
             local $next_count = 60\r\n\
             $ms_opacity_count = $next_count\r\n\
             $ms_opacity_first = 30\r\n\
             \r\n\
             [TextureOverrideBodyA]\r\n\
             ib = ResourceBodyAIB\r\n\
             $ms_opacity_count = 30\r\n\
             $ms_opacity_first = 0\r\n\
             drawindexed = $ms_opacity_count, $ms_opacity_first, 0\r\n\
             if $toggle == 1\r\n\
             $ms_opacity_count = 999\r\n\
             drawindexed = $ms_opacity_count, $ms_opacity_first, 0\r\n\
             endif\r\n\
             run = CommandListSetSecond\r\n\
             post $ms_opacity_count = 0\r\n\
             if $ms_opacity_count == 60\r\n\
             drawindexed = $ms_opacity_count, $ms_opacity_first, 0\r\n\
             endif\r\n",
        );
        let mut defaults = ToggleState::default();
        collect_defaults(&ini, &mut defaults);
        let harvested = harvest(&ini, &defaults);
        let ranges = harvested
            .draws_for("ResourceBodyAIB")
            .expect("variable drawindexed ranges");
        assert_eq!(ranges.len(), 2);
        assert_eq!((ranges[0].count, ranges[0].start), (30, 0));
        assert_eq!((ranges[1].count, ranges[1].start), (60, 30));
    }

    #[test]
    fn relational_if_clauses_never_count_as_self_toggled_variables() {
        let ini = lines(
            "[Constants]\r\n\
             global $q550 = 0\r\n\
             global $q577 = 0\r\n\
             global persist $q546 = 0\r\n\
             [CommandListClick]\r\n\
             if $q577 == 22 || $q577 == 17\r\n\
             \t$q546 = $q546 + $q564\r\n\
             endif\r\n\
             if $q546 > 2\r\n\
             \t$q546 = 0\r\n\
             elif $q546 < 0\r\n\
             \t$q546 = 2\r\n\
             endif\r\n\
             [CommandListDraw]\r\n\
             elif ($q550 == 0 || $q550 == 1)\r\n\
             \tdrawindexed = 100, 0, 0\r\n\
             endif\r\n\
             [CommandListAnim]\r\n\
             if $fade < 1\r\n\
             \t$fade = 1 - $fade\r\n\
             endif\r\n\
             $fade = $fade + $dt * 2.15\r\n",
        );

        let self_toggled = self_toggled_variables(&ini);
        assert!(self_toggled.contains("q546"));
        assert!(!self_toggled.contains("q550"), "{self_toggled:?}");
        assert!(!self_toggled.contains("q577"), "{self_toggled:?}");
        assert!(!self_toggled.contains("fade"), "{self_toggled:?}");

        // Cyclic 0..=2 counter fills its middle value 1 even when only compared on a mirror.
        assert_eq!(
            candidate_values(&ini, "q546"),
            ["0", "1", "2"].into_iter().map(str::to_string).collect()
        );
    }

    #[test]
    fn harvest_signature_ignores_unrelated_game_draw_texture_overrides() {
        let ini = lines(
            "[TextureOverrideBody]\r\n\
             hash = 11111111\r\n\
             vb0 = ResourceBodyPos\r\n\
             ib = ResourceBodyIB\r\n\
             ps-t0 = ResourceBodyDiffuse\r\n\
             drawindexed = 30, 0, 0\r\n\
             [TextureOverrideGameProp]\r\n\
             hash = 22222222\r\n\
             if $prop_tex == 1\r\n\
             \tResource\\ZZMI\\Diffuse = ref ResourceGamePropDiffuse\r\n\
             endif\r\n",
        );
        let known: HashSet<String> = [
            "resourcebodypos",
            "resourcebodyib",
            "resourcebodydiffuse",
            "resourcegamepropdiffuse",
        ]
        .into_iter()
        .map(str::to_string)
        .collect();

        let off = harvest(&ini, &state(&[("prop_tex", "0")]));
        let on = harvest(&ini, &state(&[("prop_tex", "1")]));
        assert_eq!(
            harvest_signature_for_resources(&off, Some(&known)),
            harvest_signature_for_resources(&on, Some(&known)),
        );
    }

    #[test]
    fn cross_ini_present_and_persist_toggles_with_arithmetic_and_morph_weights() {
        let q_ini = lines(
            "namespace = M74F2\r\n\
             [Constants]\r\n\
             global persist $q546 = 0\r\n\
             global $q550 = 0\r\n\
             global $q579 = 0\r\n\
             global $q729 = 1\r\n\
             [Present]\r\n\
             run = CommandListInit\r\n\
             [CommandListInit]\r\n\
             if !$q579\r\n\
             \t$q550 = $q546\r\n\
             \t$q729 = ($q550 < 2)\r\n\
             endif\r\n\
             $q579 = 1\r\n\
             [CustomShaderMorph]\r\n\
             cs = hlsl/morph.hlsl\r\n\
             x162 = $q729\r\n\
             y162 = 1 - $q546 / 2\r\n\
             cs-t0 = ref ResourceBaseVB\r\n\
             cs-t1 = ref ResourceMorphDeltas\r\n\
             cs-u0 = ref ResourceOutVB\r\n\
             dispatch = 16,1,1\r\n",
        );
        let n_ini = lines(
            "namespace = M74F2\r\n\
             [CommandListClick]\r\n\
             $q546 = $q546 + $step\r\n\
             if $q546 > 2\r\n\
             \t$q546 = 0\r\n\
             endif\r\n",
        );
        let link_ini = lines(
            "[Constants]\r\n\
             $\\M74F2\\t903 = 42\r\n",
        );

        let slices: Vec<&[IniLine]> = vec![&q_ini, &n_ini, &link_ini];
        // Cross-namespace assignment in link_ini must not claim `t903` as declared there.
        assert!(!declares_constant(&link_ini, "t903"));
        assert!(persist_toggled_variables_many(&slices).contains("q546"));

        let mut base = ToggleState::default();
        collect_defaults(&q_ini, &mut base);
        base.set("q546", "2");
        apply_present_assignments_many(&slices, &mut base);
        assert_eq!(base.value("q550"), Some("2"));
        assert_eq!(base.value("q729"), Some("0"));

        let source = prepare_many(&slices);
        let harvested = harvest_with(&source, &base);
        assert_eq!(harvested.morph_specs.len(), 1);
        assert_eq!(harvested.morph_specs[0].rest_buffer, "resourcebasevb");
        assert_eq!(harvested.morph_specs[0].delta_buffer, "resourcemorphdeltas");
        assert_eq!(harvested.morph_specs[0].output_buffer, "resourceoutvb");
        assert_eq!(harvested.morph_specs[0].weight_exprs[0].as_deref(), Some("$q729"));
        assert_eq!(harvested.morph_specs[0].weight_exprs[1].as_deref(), Some("1 - $q546 / 2"));
    }

    #[test]
    fn skips_front_culled_outline_passes_and_marks_depth_zero_passes_translucent() {
        let ini = lines(
            "[TextureOverrideBody]\r\n\
             hash = aabbccdd\r\n\
             if !(ps-t3->Width == 4 && ps-t3->Height == 4)\r\n\
             \tib = ref ResourceIB\r\n\
             \tResource\\ZZMI\\Diffuse = ref ResourceDiffuse\r\n\
             \tResource\\ZZMI\\LightMap = ref ResourceLight\r\n\
             \tResource\\ZZMI\\MaterialMap = ref ResourceMat\r\n\
             \tdrawindexed = 60, 0, 0\r\n\
             \trun = CustomShaderOutline\r\n\
             \trun = CustomShaderSheer\r\n\
             endif\r\n\
             [CustomShaderOutline]\r\n\
             cull = front\r\n\
             drawindexed = 60, 0, 0\r\n\
             [CustomShaderSheer]\r\n\
             depth_write_mask = ZERO\r\n\
             blend[0] = ADD SRC_ALPHA INV_SRC_ALPHA\r\n\
             drawindexed = 30, 60, 0\r\n",
        );

        let harvested = harvest(&ini, &state(&[("draw_type", "1")]));
        let ranges = harvested.draws_for("ResourceIB").expect("ib ranges");
        // Outline pass (cull = front) is skipped; opaque body + translucent sheer remain.
        assert_eq!(ranges.len(), 2, "{ranges:?}");
        assert_eq!((ranges[0].count, ranges[0].opacity), (60, None));
        assert_eq!(ranges[0].light_map.as_deref(), Some("resourcelight"));
        assert_eq!(ranges[0].material_map.as_deref(), Some("resourcemat"));
        assert_eq!(ranges[1].count, 30);
        assert!(ranges[1].opacity.is_some_and(|alpha| alpha > 0.0 && alpha < 1.0));
    }

    #[test]
    fn does_not_run_false_gated_helper_commandlists_at_top_level() {
        let ini = lines(
            "[Constants]\r\n\
             global $dissolve = 0\r\n\
             [TextureOverrideBody]\r\n\
             hash = 11223344\r\n\
             ib = ResourceIB\r\n\
             if $dissolve == 1\r\n\
             \trun = CommandListDissolve\r\n\
             else\r\n\
             \tdrawindexed = 30, 0, 0\r\n\
             endif\r\n\
             [CommandListDissolve]\r\n\
             ib = ResourceIB\r\n\
             drawindexed = 999, 30, 0\r\n",
        );

        let mut defaults = ToggleState::default();
        collect_defaults(&ini, &mut defaults);
        let harvested = harvest(&ini, &defaults);
        let ranges = harvested.draws_for("ResourceIB").expect("ib ranges");
        assert_eq!(ranges.len(), 1, "{ranges:?}");
        assert_eq!(ranges[0].count, 30);
    }
}

