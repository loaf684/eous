#!/usr/bin/env python3
"""Translate ZZZ-Mod-Fixer's per-character hash data into `database.json`.

Upstream (github.com/Vonksdesu/ZZZ-Mod-Fixer, MIT) keeps one Python module per
character under `Source Codes/Assets/PlayerCharacterPYData/`. Each module is
plain data:

    CHARACTER_INFO = {"name": "Alice", "game_versions": ["2.2", ..., "3.3"]}

    def get_hash_commands(log, update_hash, ...):
        return {
            "d131acb1": [
                (log, ("2.1: Alice Hair IB Hash",)),
                (add_ib_check_if_missing,),
            ],
            ...
        }

This translator never imports, compiles, evals or otherwise executes that
source. It parses the module with Python's `ast` module (read-only syntax
tree), requires the shape above, and evaluates only literal constants, tuples,
lists and dicts. Any control flow, call, comprehension, attribute access or
computed argument is rejected with an error - a future upstream change cannot
be silently mistranslated.

The output is a strict, versioned `database.json` consumed by the Rust engine:

    schemaVersion   - must match the app's supported schema (currently 2)
    databaseVersion - monotonically increasing data version, supplied by CI
    source          - pinned upstream commit, date and derived game version
    hashCommands    - hash -> interpreted commands, arguments bound by name

Usage:

    python translate_database.py \
        --source <checkout> --out database.json \
        --ref <40-hex> --ref-date YYYY-MM-DD --version 1

    python translate_database.py ... --check    # fail if --out differs

The translator performs no network access and writes nothing except `--out`.
"""

from __future__ import annotations

import argparse
import ast
import json
import re
import sys
from pathlib import Path

REPO = "Vonksdesu/ZZZ-Mod-Fixer"
DATA_DIR = "Source Codes/Assets/PlayerCharacterPYData"
SCHEMA_VERSION = 2

# name -> parameter names, in declaration order. `*args` is marked with "*".
# Anything not listed here fails the translation: a new upstream command must be
# classified before the asset can be regenerated.
SIGNATURES: dict[str, list[str]] = {
    "log": ["*text"],
    "update_hash": ["new_hash"],
    "comment_sections": [],
    "comment_commandlists": ["commandlist_title"],
    "remove_section": ["capture_content", "capture_position"],
    "remove_indexed_sections": [
        "capture_content",
        "capture_indexed_content",
        "capture_position",
    ],
    "capture_section": ["capture_content", "capture_position"],
    "create_new_section": ["section_content", "saved_position", "capture_position"],
    # Upstream declares `trg_indices`/`transfer_indexed_sections`, but the data
    # calls it with `src_indices`/`trg_indices`. Kept verbatim so the asset
    # matches the data; the engine reports it and never runs it.
    "transfer_indexed_sections": ["src_indices", "trg_indices", "trg_counts", "fix"],
    "multiply_section_if_missing": ["equiv_hashes", "extra_title"],
    "add_ib_check_if_missing": [],
    "add_section_if_missing": ["equiv_hashes", "section_title", "section_content"],
    "skip_unfixable_update": ["component", "era"],
    # Buffer-level commands: detected and reported by ZZMM, never executed.
    "zzz_13_remap_texcoord": ["id", "old_format", "new_format", "blend_hash"],
    "zzz_12_shrink_texcoord_color": ["id"],
    "update_buffer_blend_indices": ["hash", "old_indices", "new_indices"],
}

BUFFER_COMMANDS = {
    "zzz_13_remap_texcoord",
    "zzz_12_shrink_texcoord_color",
    "update_buffer_blend_indices",
}

HASH_RE = re.compile(r"[a-f0-9]{8}")
GAME_VERSION_RE = re.compile(r"(?:[0-9]|[1-9][0-9])\.(?:[0-9]|[1-9][0-9])")
MAX_LABEL = 1024
MAX_SECTION = 8192


class TranslationError(Exception):
    """The upstream source does not match the data shape this tool accepts."""


def _literal(node: ast.AST, where: str):
    """Evaluate a node only if it is a JSON-like literal. Never runs code."""
    if isinstance(node, ast.Constant):
        value = node.value
        if value is None or isinstance(value, (str, int, bool)):
            return value
        raise TranslationError(f"{where}: unsupported constant {type(value).__name__}")
    if isinstance(node, ast.Tuple):
        return tuple(_literal(item, where) for item in node.elts)
    if isinstance(node, ast.List):
        return [_literal(item, where) for item in node.elts]
    if isinstance(node, ast.Dict):
        result = {}
        for key, value in zip(node.keys, node.values):
            if key is None:
                raise TranslationError(f"{where}: dict unpacking is not supported")
            if not isinstance(key, ast.Constant) or not isinstance(key.value, str):
                raise TranslationError(f"{where}: dict keys must be string literals")
            result[key.value] = _literal(value, where)
        return result
    raise TranslationError(
        f"{where}: unsupported expression {type(node).__name__}; "
        "only literals are accepted (no calls, names or operators)"
    )


def _plain(value):
    if isinstance(value, (list, tuple)):
        return [_plain(item) for item in value]
    return value


def _bind(command: str, args, where: str) -> dict:
    params = SIGNATURES[command]
    varargs = bool(params) and params[0].startswith("*")
    vararg_name = params[0].lstrip("*") if varargs else ""

    if isinstance(args, dict):
        if varargs:
            raise TranslationError(f"{where}: keyword args are not supported for *args")
        unknown = set(args) - set(params)
        if unknown:
            raise TranslationError(f"{where}: unknown parameter(s) {sorted(unknown)}")
        bound = {name: None for name in params}
        bound.update(args)
        return {name: _plain(value) for name, value in bound.items()}

    positional = list(args)
    if varargs:
        return {vararg_name: [_plain(value) for value in positional]}

    if len(positional) > len(params):
        raise TranslationError(
            f"{where}: {len(positional)} args for {command} ({len(params)} parameters)"
        )
    bound = {name: None for name in params}
    for name, value in zip(params, positional):
        bound[name] = value
    return {name: _plain(value) for name, value in bound.items()}


def _check_string(value, what: str, limit: int) -> str:
    if not isinstance(value, str):
        raise TranslationError(f"{what}: expected a string")
    if len(value) > limit:
        raise TranslationError(f"{what}: longer than {limit} characters")
    if "\x00" in value:
        raise TranslationError(f"{what}: contains a NUL byte")
    return value


# Parameters upstream leaves at their default when the data omits them. The
# asset keeps the null so the argument list stays aligned with the signature.
OPTIONAL_ARGUMENTS = {"blend_hash", "trg_counts", "fix", "component", "era"}


def _check_args(command: str, args: dict, where: str) -> None:
    """Reject arguments the engine cannot safely consume as plain data."""
    for key, value in args.items():
        if value is None and key in OPTIONAL_ARGUMENTS:
            continue
        if key in ("text",):
            if not isinstance(value, list):
                raise TranslationError(f"{where}: {command}.{key} must be a list")
            if not 1 <= len(value) <= 16:
                raise TranslationError(f"{where}: {command}.{key} has an invalid length")
            for item in value:
                _check_string(item, f"{where}: {command}.{key}", MAX_LABEL)
        elif key == "id":
            _check_string(value, f"{where}: {command}.{key}", 64)
        elif key in ("new_hash", "hash", "blend_hash"):
            if value is None and key == "blend_hash":
                continue
            _check_string(value, f"{where}: {command}.{key}", 32)
            if value and not re.fullmatch(r"[a-fA-F0-9]+", value):
                raise TranslationError(f"{where}: {command}.{key} is not hex")
        elif key == "equiv_hashes":
            values = value if isinstance(value, list) else [value]
            if not 1 <= len(values) <= 64:
                raise TranslationError(f"{where}: {command}.{key} has an invalid length")
            for item in values:
                _check_string(item, f"{where}: {command}.{key}", 32)
                if not HASH_RE.fullmatch(item):
                    raise TranslationError(f"{where}: {command}.{key} contains a bad hash")
        elif key == "section_content":
            _check_string(value, f"{where}: {command}.{key}", MAX_SECTION)
        elif key in ("section_title", "extra_title", "component", "era", "commandlist_title"):
            if value is not None:
                _check_string(value, f"{where}: {command}.{key}", MAX_LABEL)
        elif key in ("capture_content", "capture_indexed_content", "capture_position",
                     "saved_position"):
            _check_string(value, f"{where}: {command}.{key}", MAX_LABEL)
        elif key in ("old_format", "new_format"):
            if not isinstance(value, list) or not 1 <= len(value) <= 32:
                raise TranslationError(f"{where}: {command}.{key} must be a short list")
            for item in value:
                _check_string(item, f"{where}: {command}.{key}", 8)
        elif key in ("old_indices", "new_indices"):
            if not isinstance(value, list) or not 1 <= len(value) <= 256:
                raise TranslationError(f"{where}: {command}.{key} must be a short list")
            for item in value:
                if not isinstance(item, int) or isinstance(item, bool) or not 0 <= item <= 65535:
                    raise TranslationError(f"{where}: {command}.{key} holds an invalid index")
        elif key in ("src_indices", "trg_indices", "trg_counts"):
            values = value if isinstance(value, list) else [value]
            for item in values:
                if isinstance(item, int) and not isinstance(item, bool):
                    if key == "trg_counts" and item >= 0:
                        continue
                    raise TranslationError(f"{where}: {command}.{key} holds a bad index")
                _check_string(item, f"{where}: {command}.{key}", 32)
                if not re.fullmatch(r"-?[0-9]+", item):
                    raise TranslationError(f"{where}: {command}.{key} holds a bad index")
        elif key == "fix":
            if not isinstance(value, bool):
                raise TranslationError(f"{where}: {command}.{key} must be a boolean")
        else:  # pragma: no cover - SIGNATURES and this list are asserted by tests
            raise TranslationError(f"{where}: no validator for {command}.{key}")


def _normalize_command_nodes(node: ast.List, where: str, command_names: set[str]) -> list[dict]:
    if not 1 <= len(node.elts) <= 64:
        raise TranslationError(f"{where}: invalid command count")

    commands = []
    for entry in node.elts:
        if not isinstance(entry, ast.Tuple) or not entry.elts:
            raise TranslationError(f"{where}: malformed command entry")
        klass_node = entry.elts[0]
        if not isinstance(klass_node, ast.Name) or klass_node.id not in command_names:
            raise TranslationError(
                f"{where}: command must be one of the get_hash_commands parameters"
            )
        klass = klass_node.id
        if klass not in SIGNATURES:
            raise TranslationError(f"{where}: unknown command {klass!r}")
        rest = entry.elts[1:]
        if len(rest) > 1:
            raise TranslationError(f"{where}: {klass} has more than one argument group")
        args = _literal(rest[0], where) if rest else ()
        if not isinstance(args, (list, tuple, dict)):
            raise TranslationError(f"{where}: {klass} args must be a tuple or dict")
        bound = _bind(klass, args, where)
        _check_args(klass, bound, where)
        commands.append({"cmd": klass, "args": bound})
    return commands


def _character_info(body: ast.Assign, where: str) -> dict:
    if len(body.targets) != 1 or not isinstance(body.targets[0], ast.Name):
        raise TranslationError(f"{where}: CHARACTER_INFO must assign one name")
    if body.targets[0].id != "CHARACTER_INFO":
        raise TranslationError(f"{where}: only CHARACTER_INFO may be assigned")
    info = _literal(body.value, where)
    if not isinstance(info, dict) or set(info) != {"name", "game_versions"}:
        raise TranslationError(
            f"{where}: CHARACTER_INFO must hold exactly name and game_versions"
        )
    name = _check_string(info["name"], f"{where}: CHARACTER_INFO.name", 128)
    versions = info["game_versions"]
    if not isinstance(versions, list) or not versions:
        raise TranslationError(f"{where}: CHARACTER_INFO.game_versions must be a list")
    for version in versions:
        _check_string(version, f"{where}: game version", 16)
        if not GAME_VERSION_RE.fullmatch(version):
            raise TranslationError(f"{where}: malformed game version {version!r}")
    return {"name": name, "game_versions": versions}


def parse_module(path: Path) -> tuple[str, list[str], dict]:
    """Parse one module without executing it.

    Returns `(character, game_versions, {hash: entry})`. Anything beyond the
    reviewed data shape raises TranslationError.
    """
    where = path.name
    try:
        source = path.read_text(encoding="utf-8-sig")
        tree = ast.parse(source, filename=path.name)
    except (OSError, SyntaxError, UnicodeError) as error:
        raise TranslationError(f"{where}: cannot be parsed as Python: {error}") from error

    if not tree.body:
        raise TranslationError(f"{where}: empty module")
    head = tree.body[0]
    if not (isinstance(head, ast.Expr) and isinstance(head.value, ast.Constant)
            and isinstance(head.value.value, str)):
        raise TranslationError(f"{where}: module must start with a docstring")

    functions = [node for node in tree.body[1:] if isinstance(node, ast.FunctionDef)]
    others = [node for node in tree.body[1:] if not isinstance(node, ast.FunctionDef)]
    if others and not (len(others) == 1 and isinstance(others[0], ast.Assign)):
        raise TranslationError(
            f"{where}: unexpected module-level statement {type(others[0]).__name__}"
        )
    if len(functions) != 1 or functions[0].name != "get_hash_commands":
        raise TranslationError(f"{where}: expected exactly get_hash_commands()")

    info = None
    for node in others:
        info = _character_info(node, where)
    if info is None:
        raise TranslationError(f"{where}: missing CHARACTER_INFO")

    fn = functions[0]
    params = [arg.arg for arg in (*fn.args.posonlyargs, *fn.args.args)]
    if fn.args.vararg or fn.args.kwonlyargs:
        raise TranslationError(f"{where}: variadic parameters are not supported")
    if not params:
        raise TranslationError(f"{where}: get_hash_commands has no command parameters")
    command_names = set(params)
    if len(command_names) != len(params):
        raise TranslationError(f"{where}: duplicate command parameter")
    missing_params = set(SIGNATURES) - command_names
    if missing_params:
        raise TranslationError(f"{where}: missing command parameters {sorted(missing_params)}")

    body = fn.body
    if body and isinstance(body[0], ast.Expr) and isinstance(body[0].value, ast.Constant) \
            and isinstance(body[0].value.value, str):
        body = body[1:]
    if len(body) != 1 or not isinstance(body[0], ast.Return):
        raise TranslationError(
            f"{where}: get_hash_commands may contain a docstring and exactly one return"
        )
    result = body[0].value
    if not isinstance(result, ast.Dict):
        raise TranslationError(f"{where}: get_hash_commands must return a dict literal")

    entries = {}
    for key, value in zip(result.keys, result.values):
        if key is None or not isinstance(key, ast.Constant) or not isinstance(key.value, str):
            raise TranslationError(f"{where}: hash keys must be string literals")
        hash_id = key.value
        if not HASH_RE.fullmatch(hash_id):
            raise TranslationError(f"{where}: {hash_id!r} is not a lowercase 8-hex hash")
        if not isinstance(value, ast.List):
            raise TranslationError(f"{where}:{hash_id}: commands must be a list literal")
        commands = _normalize_command_nodes(
            value, f"{where}:{hash_id}", command_names
        )
        label = next(
            (
                " - ".join(part for part in command["args"]["text"] if part)
                for command in commands
                if command["cmd"] == "log"
            ),
            f"{path.stem} {hash_id}",
        )
        entries[hash_id] = {
            "character": path.stem,
            "label": label,
            "commands": commands,
        }

    return path.stem, info["game_versions"], entries


def _version_tuple(version: str) -> tuple[int, int]:
    major, minor = version.split(".")
    return int(major), int(minor)


def translate(source: Path, ref: str, ref_date: str, database_version: int,
              min_modules: int = 80) -> dict:
    data_dir = source / DATA_DIR
    if not data_dir.is_dir():
        data_dir = source
    modules = sorted(
        (path for path in data_dir.glob("*.py") if path.name != "__init__.py"),
        key=lambda path: path.name,
    )
    if not modules:
        raise TranslationError(f"no character modules under {data_dir}")
    if len(modules) < min_modules:
        raise TranslationError(f"only {len(modules)} character modules found")

    entries: dict[str, dict] = {}
    collisions: dict[str, list[str]] = {}
    histogram: dict[str, int] = {}
    versions: set[str] = set()

    for path in modules:
        character, game_versions, parsed = parse_module(path)
        versions.update(game_versions)
        for hash_id, entry in parsed.items():
            if hash_id in entries:
                collisions.setdefault(hash_id, [entries[hash_id]["character"]]).append(
                    character
                )
            entries[hash_id] = entry
            for command in entry["commands"]:
                histogram[command["cmd"]] = histogram.get(command["cmd"], 0) + 1

    game_version = max(versions, key=_version_tuple)
    ordered = {hash_id: entries[hash_id] for hash_id in sorted(entries)}

    return {
        "schemaVersion": SCHEMA_VERSION,
        "databaseVersion": database_version,
        "source": {
            "repo": f"https://github.com/{REPO}",
            "ref": ref,
            "refDate": ref_date,
            "gameVersion": game_version,
            "dataDir": DATA_DIR,
            "license": "MIT (Copyright (c) 2026 VonksDesuuu; original by petrascyll)",
        },
        "characters": len(modules),
        "hashCount": len(ordered),
        "commands": {"used": sorted(histogram), "bufferPass": sorted(BUFFER_COMMANDS)},
        "hashCommands": ordered,
    }


def render(document: dict) -> str:
    return json.dumps(document, indent=1, ensure_ascii=False) + "\n"


def validate_inputs(ref: str, ref_date: str, version: int) -> None:
    if not re.fullmatch(r"[0-9a-f]{40}", ref):
        raise TranslationError("--ref must be a lowercase 40-hex commit SHA")
    if not re.fullmatch(r"[0-9]{4}-[0-9]{2}-[0-9]{2}", ref_date):
        raise TranslationError("--ref-date must be YYYY-MM-DD")
    if version < 1:
        raise TranslationError("--version must be a positive integer")


def main() -> int:
    parser = argparse.ArgumentParser(prog="translate_database.py")
    parser.add_argument("--source", type=Path, required=True,
                        help=f"checkout of {REPO} (contains '{DATA_DIR}')")
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--ref", required=True, help="pinned upstream commit SHA")
    parser.add_argument("--ref-date", required=True, help="upstream commit date")
    parser.add_argument("--version", type=int, required=True,
                        help="monotonic databaseVersion for the output")
    parser.add_argument("--check", action="store_true",
                        help="compare with --out instead of writing it")
    args = parser.parse_args()

    try:
        validate_inputs(args.ref, args.ref_date, args.version)
        document = translate(args.source, args.ref, args.ref_date, args.version)
        text = render(document)
    except TranslationError as error:
        print(f"translate_database: {error}", file=sys.stderr)
        return 1

    if args.check:
        try:
            current = args.out.read_text(encoding="utf-8")
        except OSError as error:
            print(f"translate_database: cannot read {args.out}: {error}", file=sys.stderr)
            return 1
        if current != text:
            print(f"translate_database: {args.out} is stale", file=sys.stderr)
            return 1
        print(f"{args.out} is up to date")
        return 0

    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(text, encoding="utf-8", newline="\n")
    print(f"modules:   {document['characters']}")
    print(f"hashes:    {document['hashCount']}")
    print(f"version:   {document['databaseVersion']} (schema {document['schemaVersion']})")
    print(f"game:      {document['source']['gameVersion']}")
    print(f"size:      {args.out.stat().st_size / (1024 * 1024):.2f} MiB")
    return 0


if __name__ == "__main__":
    sys.exit(main())