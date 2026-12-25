#!/usr/bin/env python3
"""Fails if the SARIF reports of a directory hold a security finding of medium severity or above.

Usage: check-sarif.py <directory>

Prints only their number: the CI logs are public, the details are in the Security tab of the
repository.
"""

import json
import sys
from pathlib import Path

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
                yield rule


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    reports = sorted(Path(sys.argv[1]).glob("*.sarif"))
    if not reports:
        sys.exit(f"No SARIF report in {sys.argv[1]}")
    count = sum(len(list(findings(json.loads(r.read_text())))) for r in reports)
    print(f"Critical, high or medium findings: {count}")
    if count:
        sys.exit("See the Security tab of the repository.")


if __name__ == "__main__":
    main()
