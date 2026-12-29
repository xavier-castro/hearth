#!/usr/bin/env python3
"""Check the plugin's i18n catalogs against the plugin's QML sources.

- every strings.t()/strings.tn() key in the QML is defined in en.json
- en.json has no key the QML never uses
- every other catalog has exactly the keys en.json has, with the same placeholders
- plural entries in en.json use exactly the categories English needs: one, other
"""

import json
import re
import sys
from pathlib import Path

plugin = Path(sys.argv[1] if len(sys.argv) > 1 else "plugin")
i18n = plugin / "i18n"
qml = "\n".join(path.read_text(encoding="utf-8") for path in sorted(plugin.glob("*.qml")))
used = set(re.findall(r'strings\.t[n]?\(\s*"([^"]+)"', qml))
placeholder = re.compile(r"%\d+")


def placeholders(text):
    return set(placeholder.findall(text))


def main():
    errors = []
    en = json.loads((i18n / "en.json").read_text(encoding="utf-8"))
    if not isinstance(en, dict):
        sys.exit("en.json is not a JSON object")

    for key in sorted(used - en.keys()):
        errors.append(f"QML uses {key!r} but en.json does not define it")
    for key in sorted(en.keys() - used):
        errors.append(f"en.json defines {key!r} but no QML uses it")
    for key, value in en.items():
        if isinstance(value, dict) and set(value.keys()) != {"one", "other"}:
            errors.append(f"en.json {key!r} plural forms must be one and other, got {sorted(value.keys())}")
        elif not isinstance(value, (str, dict)):
            errors.append(f"en.json {key!r} must be a string or a plural object")

    for catalog in sorted(i18n.glob("*.json")):
        if catalog.name == "en.json":
            continue
        data = json.loads(catalog.read_text(encoding="utf-8"))
        for key in sorted(en.keys() - data.keys()):
            errors.append(f"{catalog.name} is missing {key!r}")
        for key in sorted(data.keys() - en.keys()):
            errors.append(f"{catalog.name} defines {key!r} that en.json does not have")
        for key in sorted(set(en) & set(data)):
            source, translated = en[key], data[key]
            if isinstance(source, str) != isinstance(translated, str):
                errors.append(f"{catalog.name} {key!r} has a different shape than en.json")
            elif isinstance(source, str):
                if placeholders(source) != placeholders(translated):
                    errors.append(f"{catalog.name} {key!r} has different placeholders than en.json")
            else:
                if set(source.keys()) != set(translated.keys()):
                    errors.append(
                        f"{catalog.name} {key!r} plural forms {sorted(translated.keys())} differ from en.json {sorted(source.keys())}"
                    )
                for form in sorted(set(source.keys()) & set(translated.keys())):
                    if placeholders(source[form]) != placeholders(translated[form]):
                        errors.append(f"{catalog.name} {key!r} plural {form!r} has different placeholders than en.json")

    if errors:
        for error in errors:
            print(f"catalog: {error}", file=sys.stderr)
        sys.exit(1)
    print(f"catalogs ok: {len(en)} strings in en.json, {len(used)} used in QML")


if __name__ == "__main__":
    main()
