#!/usr/bin/env python3
"""Fails if the SARIF reports of a directory hold a security finding of medium severity or above.

Usage: check-sarif.py <directory>

The false positives listed in .github/codeql-accepted.json are left out, up to their number in each
file. Prints only numbers: the CI logs are public, the details are in the Security tab of the
repository.
"""

import json
import sys
from collections import Counter
from pathlib import Path

ACCEPTED = Path(__file__).resolve().parent.parent / ".github/codeql-accepted.json"
MEDIUM = 4.0  # CVSS


def severity(properties):
    """Severity of a rule. A security rule without a known severity counts as critical."""
    if properties is None:
        return 10.0
    if "security-severity" in properties:
        return float(properties["security-severity"])
    # Quality rules have no security severity and no "security" tag.
    return 10.0 if "security" in properties.get("tags", []) else 0.0


def findings(report):
    for run in report["runs"]:
        tool = run["tool"]
        rules = {
            rule["id"]: rule.get("properties", {})
            for component in [tool["driver"], *tool.get("extensions", [])]
            for rule in component.get("rules", [])
        }
        for result in run["results"]:
            rule = result.get("ruleId") or result.get("rule", {}).get("id")
            if severity(rules.get(rule)) >= MEDIUM:
                location = result["locations"][0]["physicalLocation"]
                yield rule, location["artifactLocation"]["uri"]


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    reports = sorted(Path(sys.argv[1]).glob("*.sarif"))
    if not reports:
        sys.exit(f"No SARIF report in {sys.argv[1]}")
    found = Counter(f for r in reports for f in findings(json.loads(r.read_text())))
    total = sum(found.values())
    for entry in json.loads(ACCEPTED.read_text()):
        key = (entry["rule"], entry["path"])
        # Without a number, for files that hold only tests: any number.
        found[key] -= min(found[key], entry.get("count", found[key]))
    count = sum(found.values())
    print(f"Critical, high or medium findings: {count}, and {total - count} accepted")
    if count:
        sys.exit("See the Security tab of the repository.")


if __name__ == "__main__":
    main()
