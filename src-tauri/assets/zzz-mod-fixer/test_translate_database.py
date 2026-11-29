#!/usr/bin/env python3
"""Focused tests for the static, non-executing database translator."""

from __future__ import annotations

import json
import tempfile
import unittest
from pathlib import Path

import translate_database as translator

PARAMS = (
    "log, update_hash, comment_sections, comment_commandlists, remove_section, "
    "remove_indexed_sections, capture_section, create_new_section, "
    "transfer_indexed_sections, multiply_section_if_missing, "
    "add_ib_check_if_missing, add_section_if_missing, skip_unfixable_update, "
    "zzz_13_remap_texcoord, zzz_12_shrink_texcoord_color, "
    "update_buffer_blend_indices"
)


def module(name: str, versions: list[str], body: str) -> str:
    return f'''"""
{name} Character Hash Commands
"""

CHARACTER_INFO = {{"name": "{name}", "game_versions": {json.dumps(versions)}}}

def get_hash_commands({PARAMS}):
    """Returns the hash commands."""
    return {body}
'''


class TranslatorTests(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.root = Path(self._tmp.name) / translator.DATA_DIR
        self.root.mkdir(parents=True)

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def write(self, filename: str, text: str) -> Path:
        path = self.root / filename
        path.write_text(text, encoding="utf-8")
        return path

    def test_extracts_literal_commands_and_binds_argument_names(self) -> None:
        self.write(
            "Alice.py",
            module(
                "Alice",
                ["3.0", "3.3"],
                """{
                "0123abcd": [
                    (log, ("3.3: Alice Hair IB Hash",)),
                    (add_ib_check_if_missing,),
                    (update_hash, ("deadbeef",)),
                    (multiply_section_if_missing, (("11111111", "22222222"), "Alice.Hair.1024")),
                    (skip_unfixable_update, ("Alice Hair IB Hash", "3.0 - 3.2")),
                ]
            }""",
            ),
        )

        character, versions, entries = translator.parse_module(self.root / "Alice.py")
        self.assertEqual(character, "Alice")
        self.assertEqual(versions, ["3.0", "3.3"])
        entry = entries["0123abcd"]
        self.assertEqual(entry["character"], "Alice")
        self.assertEqual(entry["label"], "3.3: Alice Hair IB Hash")
        self.assertEqual([command["cmd"] for command in entry["commands"]], [
            "log",
            "add_ib_check_if_missing",
            "update_hash",
            "multiply_section_if_missing",
            "skip_unfixable_update",
        ])
        self.assertEqual(entry["commands"][0]["args"], {"text": ["3.3: Alice Hair IB Hash"]})
        self.assertEqual(entry["commands"][2]["args"], {"new_hash": "deadbeef"})
        self.assertEqual(
            entry["commands"][3]["args"]["equiv_hashes"],
            ["11111111", "22222222"],
        )
        self.assertEqual(
            entry["commands"][4]["args"],
            {"component": "Alice Hair IB Hash", "era": "3.0 - 3.2"},
        )

    def test_control_flow_is_rejected_not_interpreted(self) -> None:
        self.write(
            "Bad.py",
            module(
                "Bad",
                ["3.3"],
                "{}  # replaced below",
            ).replace(
                '    return {}  # replaced below',
                """    out = {}
    for name in ("0123abcd",):
        out[name] = [(log, ("x",))]
    return out""",
            ),
        )
        with self.assertRaises(translator.TranslationError):
            translator.parse_module(self.root / "Bad.py")

    def test_calls_and_computed_arguments_are_rejected(self) -> None:
        for body in (
            '{ "0123abcd": [(log, ("x",)), (update_hash, make_hash())] }',
            '{ "0123abcd": [(log, ("a" + "b",))] }',
            '{ "0123abcd": [(log, ("x",)), (getattr(log, "execute"),)] }',
        ):
            path = self.write("Bad.py", module("Bad", ["3.3"], body))
            with self.assertRaises(translator.TranslationError):
                translator.parse_module(path)

    def test_unknown_commands_and_bad_hashes_are_rejected(self) -> None:
        for body in (
            '{ "0123abcd": [(run_shell, ("rm -rf",))] }',
            '{ "0123ABCD": [(log, ("x",))] }',
            '{ "0123abcd": [(update_hash, ("../../x",))] }',
            '{ "0123abcd": [(log, ("x", 7))] }',
        ):
            path = self.write("Bad.py", module("Bad", ["3.3"], body))
            with self.assertRaises(translator.TranslationError):
                translator.parse_module(path)

    def test_module_level_side_effects_are_never_executed(self) -> None:
        sentinel = Path(self._tmp.name) / "sentinel.txt"
        text = module("Evil", ["3.3"], '{ "0123abcd": [(log, ("x",))] }')
        text += f'\nopen({str(sentinel)!r}, "w", encoding="utf-8").write("executed")\n'
        path = self.write("Evil.py", text)

        with self.assertRaises(translator.TranslationError):
            translator.parse_module(path)
        self.assertFalse(sentinel.exists(), "the translator executed upstream source")

    def test_duplicate_hashes_use_the_last_module_like_upstream(self) -> None:
        self.write("A.py", module("A", ["3.3"], '{ "0123abcd": [(update_hash, ("aaaaaaaa",))] }'))
        self.write("B.py", module("B", ["3.10"], '{ "0123abcd": [(update_hash, ("bbbbbbbb",))] }'))

        document = translator.translate(
            self.root, "a" * 40, "2026-11-21", 5, min_modules=1
        )
        self.assertEqual(document["schemaVersion"], 2)
        self.assertEqual(document["databaseVersion"], 5)
        self.assertEqual(document["characters"], 2)
        self.assertEqual(document["hashCount"], 1)
        self.assertEqual(
            document["hashCommands"]["0123abcd"]["commands"][0]["args"]["new_hash"],
            "bbbbbbbb",
        )
        self.assertEqual(document["source"]["gameVersion"], "3.10")
        self.assertEqual(document["commands"]["used"], ["update_hash"])

    def test_output_round_trips_through_json_and_is_deterministic(self) -> None:
        self.write("A.py", module("A", ["3.3"], '{ "0123abcd": [(log, ("x",))] }'))
        first = translator.render(
            translator.translate(self.root, "a" * 40, "2026-11-21", 2, min_modules=1)
        )
        second = translator.render(
            translator.translate(self.root, "a" * 40, "2026-11-21", 2, min_modules=1)
        )
        self.assertEqual(first, second)
        self.assertTrue(first.endswith("\n"))
        self.assertEqual(json.loads(first)["schemaVersion"], 2)


if __name__ == "__main__":
    unittest.main()