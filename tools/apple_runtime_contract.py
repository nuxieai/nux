#!/usr/bin/env python3

from __future__ import annotations

import hashlib
import json
import pathlib
import re
import sys
import tempfile
import unicodedata

try:
    from .android_elf_api23 import FORBIDDEN_COMPILER_PACKAGES, find_compiler_symbols
    from .luau_bytecode_contract import (
        LUAU_BYTECODE_VERSION_SOURCE,
        expected_luau_bytecode_bounds_for_build_inputs as _shared_expected_bounds_for_build_inputs,
        luau_bytecode_version_bounds as _shared_luau_bytecode_version_bounds,
        validate_luau_bytecode_version_bounds as _shared_validate_luau_bytecode_version_bounds,
    )
except ImportError:
    from android_elf_api23 import (  # type: ignore[no-redef]
        FORBIDDEN_COMPILER_PACKAGES,
        find_compiler_symbols,
    )
    from luau_bytecode_contract import (  # type: ignore[no-redef]
        LUAU_BYTECODE_VERSION_SOURCE,
        expected_luau_bytecode_bounds_for_build_inputs as _shared_expected_bounds_for_build_inputs,
        luau_bytecode_version_bounds as _shared_luau_bytecode_version_bounds,
        validate_luau_bytecode_version_bounds as _shared_validate_luau_bytecode_version_bounds,
    )


BUILD_INPUT_KEYS = {
    "configuration",
    "features",
    "files",
    "luauBytecodeVersionMin",
    "luauBytecodeVersionMax",
    "packages",
    "rootPackage",
    "schemaVersion",
    "targets",
}
BUILD_TARGETS = {
    "aarch64-apple-darwin",
    "aarch64-apple-ios",
    "aarch64-apple-ios-sim",
    "x86_64-apple-darwin",
    "x86_64-apple-ios",
}
SEMVER = re.compile(r"[0-9]+\.[0-9]+\.[0-9]+(?:[-+][0-9A-Za-z.-]+)?\Z")
SOURCE_REVISION = re.compile(r"[0-9a-f]{40}(?:-dirty\.[0-9a-f]{64})?\Z")
SHA256 = re.compile(r"[0-9a-f]{64}\Z")
HEADER_FUNCTION = re.compile(r"\b(nux_[a-z0-9_]+)\s*\(")
EXPORTED_FUNCTION = re.compile(r"_nux_[a-z0-9_]+\Z")
FULL_APPLE_TARGETS = BUILD_TARGETS
IOS_TARGETS = {
    "aarch64-apple-ios",
    "aarch64-apple-ios-sim",
    "x86_64-apple-ios",
}
SIMULATOR_ONLY_TARGETS = {"aarch64-apple-ios-sim"}
SHIPPING_ROOT_PACKAGE = "nux-apple-product-extension"
SHIPPING_FEATURES = ["apple-runtime"]
RETIRED_PACKAGES = {
    "nux-apple-runtime",
    "nux-container",
    "nuxie-apple-adapter",
    "nuxie-product",
    "nuxie-product-scripting",
}
REPO_ROOT = pathlib.Path(__file__).resolve().parents[1]
IMMUTABLE_V04_BASELINE_PATH = (
    REPO_ROOT / "crates/nux-capi/size-baseline-apple-runtime-v0.4.0.json"
)
IMMUTABLE_V04_BASELINE_DOCUMENT_SHA256 = (
    "0a42068e520e038ad17d11127d7b8e35eef12f2d48c9c1908645b3beeb19fea4"
)


class ContractError(ValueError):
    pass


def _string(document: dict[str, object], key: str) -> str:
    value = document.get(key)
    if not isinstance(value, str):
        raise ContractError(f"{key} must be a string")
    if any(unicodedata.category(character) == "Cc" for character in value):
        raise ContractError(f"{key} contains a control character")
    return value


def luau_bytecode_version_bounds(repo_root: pathlib.Path | None = None) -> tuple[int, int]:
    """Read (VERSION_MIN, VERSION_MAX) directly from nux-luau-vm."""
    return _shared_luau_bytecode_version_bounds(
        REPO_ROOT if repo_root is None else repo_root,
        error_cls=ContractError,
    )


def _validate_luau_bytecode_version_bounds(
    document: dict[str, object],
    *,
    expected_bounds: tuple[int, int] | None = None,
) -> tuple[int, int]:
    return _shared_validate_luau_bytecode_version_bounds(
        document,
        expected_bounds=expected_bounds,
        error_cls=ContractError,
    )


def validate_compiler_free(nm_output: str) -> None:
    """Fail if any symbol belongs to a compiler crate (primer_compile, etc.)."""
    names = [line.strip().split()[-1] for line in nm_output.splitlines() if line.strip()]
    if not names:
        raise ContractError("compiler-free symbol list is empty")
    leaked = find_compiler_symbols(names)
    if leaked:
        raise ContractError(
            f"shipping library contains forbidden compiler crate symbols ({len(leaked)}): {leaked[:5]}"
        )


def validate_symbol_partitions(
    manifests: dict[str, str], exported: str
) -> None:
    if not manifests:
        raise ContractError("symbol partitions are empty")
    partitions: dict[str, set[str]] = {}
    owner: dict[str, str] = {}
    for name, encoded in manifests.items():
        lines = encoded.splitlines()
        if not lines or lines != sorted(set(lines)):
            raise ContractError(f"symbol partition {name} is not unique and sorted")
        if any(re.fullmatch(r"nux_[a-z0-9_]+", symbol) is None for symbol in lines):
            raise ContractError(f"symbol partition {name} has a malformed export")
        partition = set(lines)
        for symbol in partition:
            previous = owner.get(symbol)
            if previous is not None:
                raise ContractError(
                    f"symbol partition overlap: {symbol} belongs to {previous} and {name}"
                )
            owner[symbol] = name
        partitions[name] = partition

    expected = {f"_{symbol}" for partition in partitions.values() for symbol in partition}
    actual = {
        line.strip()
        for line in exported.splitlines()
        if EXPORTED_FUNCTION.fullmatch(line.strip()) is not None
    }
    if actual != expected:
        missing = sorted(expected - actual)
        extra = sorted(actual - expected)
        raise ContractError(
            f"partitioned public symbol set differs: missing={missing}, extra={extra}"
        )


def validate_header_symbol_partitions(header: str, manifests: dict[str, str]) -> None:
    """Require a generated header to declare exactly the manifest union.

    This intentionally does not apply the retired product-header identifier
    policy used by ``validate_symbols``: the mature C ABI has its own status
    vocabulary. Apple and Android extension manifests may share declarations
    whose generated guards enable either mutually exclusive platform feature;
    all other partition overlap remains invalid.
    """
    stripped = re.sub(r"/\*.*?\*/|//[^\r\n]*", "", header, flags=re.DOTALL)
    declared = set(HEADER_FUNCTION.findall(stripped))
    if not declared:
        raise ContractError("generated mature header declares no public nux_* functions")
    expected: set[str] = set()
    owners: dict[str, str] = {}
    platform_extensions = {"appleExtension", "androidExtension"}
    for name, encoded in manifests.items():
        lines = encoded.splitlines()
        if not lines or lines != sorted(set(lines)):
            raise ContractError(f"header symbol partition {name} is not unique and sorted")
        if any(re.fullmatch(r"nux_[a-z0-9_]+", symbol) is None for symbol in lines):
            raise ContractError(f"header symbol partition {name} has a malformed export")
        invalid_overlap = sorted(
            symbol
            for symbol in lines
            if symbol in owners
            and {owners[symbol], name} != platform_extensions
        )
        if invalid_overlap:
            raise ContractError(f"header symbol partitions overlap: {invalid_overlap}")
        for symbol in lines:
            owners.setdefault(symbol, name)
        expected.update(lines)
    if declared != expected:
        missing = sorted(expected - declared)
        extra = sorted(declared - expected)
        raise ContractError(
            f"generated mature header differs from manifests: missing={missing}, extra={extra}"
        )


def validate_slice_provenance(
    strings_output: str,
    metadata: object,
    build_inputs: object,
    target: str,
    *,
    expected_luau_bytecode_bounds: tuple[int, int] | None = None,
) -> None:
    """Bind one thin archive's embedded schema-6 identity to its build evidence."""
    if not isinstance(build_inputs, dict):
        raise ContractError("build inputs must be an object")
    input_bounds = _validate_luau_bytecode_version_bounds(
        build_inputs,
        expected_bounds=expected_luau_bytecode_bounds,
    )
    validate_artifact_set(metadata, expected_luau_bytecode_bounds=input_bounds)
    occurrences = re.findall(
        r'\{"schemaVersion":6,"rootPackage":"[^"]+"[^{}]*\}', strings_output
    )
    if len(occurrences) != 1:
        raise ContractError(
            f"{target} must contain exactly one schema-6 provenance record, "
            f"found {len(occurrences)}"
        )
    try:
        provenance = json.loads(occurrences[0])
    except json.JSONDecodeError as error:
        raise ContractError(f"{target} provenance is malformed JSON") from error
    packages = build_inputs.get("packages")
    configuration = build_inputs.get("configuration")
    if not isinstance(packages, list) or not isinstance(configuration, dict):
        raise ContractError("build inputs do not expose package/configuration identity")
    roots = [
        package
        for package in packages
        if isinstance(package, dict)
        and package.get("name") == SHIPPING_ROOT_PACKAGE
    ]
    if len(roots) != 1 or not isinstance(roots[0].get("targets"), dict):
        raise ContractError(
            f"build inputs do not contain exactly one {SHIPPING_ROOT_PACKAGE} package"
        )
    target_features = roots[0]["targets"].get(target)
    if not isinstance(target_features, list) or not all(
        isinstance(feature, str) for feature in target_features
    ):
        raise ContractError(
            f"build inputs do not describe {SHIPPING_ROOT_PACKAGE} features for {target}"
        )
    expected = {
        "schemaVersion": 6,
        "rootPackage": SHIPPING_ROOT_PACKAGE,
        "runtimeVersion": metadata["runtimeVersion"],
        "buildSourceRevision": metadata["buildSourceRevision"],
        "target": target,
        "profile": configuration.get("buildProfile"),
        "features": ",".join(sorted(target_features)),
        "rustc": configuration.get("rustc"),
        "buildInputsHash": metadata["buildInputsHash"],
        "contractFingerprint": metadata["contractFingerprint"],
    }
    if provenance != expected:
        differing = sorted(
            key
            for key in set(provenance).union(expected)
            if provenance.get(key) != expected.get(key)
        )
        raise ContractError(f"{target} provenance differs from release evidence: {differing}")


def _validate_artifact_set_identity(
    document: object,
    *,
    expected_luau_bytecode_bounds: tuple[int, int] | None = None,
) -> None:
    if not isinstance(document, dict):
        raise ContractError("distribution metadata must be a top-level object")
    expected_keys = {
        "schemaVersion",
        "runtimeVersion",
        "buildSourceRevision",
        "releaseRevision",
        "runtimeIdentity",
        "contractFingerprint",
        "buildInputsHash",
        "luauBytecodeVersionMin",
        "luauBytecodeVersionMax",
        "artifacts",
    }
    if set(document) != expected_keys:
        raise ContractError("distribution metadata has an incomplete or unknown schema")
    if document["schemaVersion"] != 7 or isinstance(document["schemaVersion"], bool):
        raise ContractError("distribution schemaVersion must be exactly 7")
    runtime_version = _string(document, "runtimeVersion")
    build_revision = _string(document, "buildSourceRevision")
    release_revision = _string(document, "releaseRevision")
    if SEMVER.fullmatch(runtime_version) is None:
        raise ContractError("runtimeVersion is not canonical SemVer")
    if SOURCE_REVISION.fullmatch(build_revision) is None:
        raise ContractError("buildSourceRevision is not an exact source identity")
    if re.fullmatch(r"[0-9a-f]{40}", release_revision) is None:
        raise ContractError("releaseRevision is not an exact clean source identity")
    if document["runtimeIdentity"] != f"{runtime_version}@{build_revision}":
        raise ContractError("runtimeIdentity does not match version and build revision")
    for key in ("contractFingerprint", "buildInputsHash"):
        if not isinstance(document[key], str) or SHA256.fullmatch(document[key]) is None:
            raise ContractError(f"{key} must be a lowercase SHA-256")
    _validate_luau_bytecode_version_bounds(
        document, expected_bounds=expected_luau_bytecode_bounds
    )


def _validate_artifact_record(artifact: object, archive_name: str, targets: set[str]) -> None:
    if not isinstance(artifact, dict) or set(artifact) != {
        "kind",
        "archiveName",
        "bundleName",
        "swiftPackageChecksum",
        "targets",
    }:
        raise ContractError("distribution artifact has a malformed schema")
    kind = artifact["kind"]
    if artifact["archiveName"] != archive_name:
        raise ContractError(f"{kind} has a noncanonical archive name")
    if artifact["bundleName"] != "Nux.xcframework":
        raise ContractError(f"{kind} has a noncanonical bundle name")
    checksum = artifact["swiftPackageChecksum"]
    if not isinstance(checksum, str) or SHA256.fullmatch(checksum) is None:
        raise ContractError(f"{kind} has a malformed SwiftPM checksum")
    artifact_targets = artifact["targets"]
    if not isinstance(artifact_targets, list) or artifact_targets != sorted(targets):
        raise ContractError(f"{kind} does not contain its exact target set")


def validate_distribution_metadata(
    document: object,
    *,
    expected_luau_bytecode_bounds: tuple[int, int] | None = None,
) -> None:
    _validate_artifact_set_identity(
        document, expected_luau_bytecode_bounds=expected_luau_bytecode_bounds
    )
    assert isinstance(document, dict)
    artifacts = document["artifacts"]
    if not isinstance(artifacts, list) or len(artifacts) != 2:
        raise ContractError("distribution must describe exactly two artifacts")
    expected = {
        "full-apple": (
            "Nux.xcframework.zip",
            FULL_APPLE_TARGETS,
        ),
        "ios-only": (
            "Nux-iOS.xcframework.zip",
            IOS_TARGETS,
        ),
    }
    if [artifact.get("kind") for artifact in artifacts if isinstance(artifact, dict)] != [
        "full-apple",
        "ios-only",
    ]:
        raise ContractError("distribution artifacts must be ordered full-apple then ios-only")
    checksums: set[str] = set()
    for artifact in artifacts:
        if not isinstance(artifact, dict):
            raise ContractError("distribution artifact has a malformed schema")
        kind = artifact.get("kind")
        if kind not in expected:
            raise ContractError(f"unknown distribution artifact kind: {kind}")
        archive_name, targets = expected[kind]
        _validate_artifact_record(artifact, archive_name, targets)
        checksums.add(artifact["swiftPackageChecksum"])
    if len(checksums) != 2:
        raise ContractError("distribution artifacts must have distinct archive checksums")


def validate_simulator_only_metadata(
    document: object,
    *,
    expected_luau_bytecode_bounds: tuple[int, int] | None = None,
) -> None:
    """A local build of the arm64 simulator slice alone; never a release."""
    _validate_artifact_set_identity(
        document, expected_luau_bytecode_bounds=expected_luau_bytecode_bounds
    )
    assert isinstance(document, dict)
    artifacts = document["artifacts"]
    if (
        not isinstance(artifacts, list)
        or len(artifacts) != 1
        or not isinstance(artifacts[0], dict)
        or artifacts[0].get("kind") != "simulator-only"
    ):
        raise ContractError("a simulator-only build describes exactly one simulator-only artifact")
    _validate_artifact_record(
        artifacts[0], "Nux-simulator.xcframework.zip", SIMULATOR_ONLY_TARGETS
    )


def validate_artifact_set(
    document: object,
    *,
    expected_luau_bytecode_bounds: tuple[int, int] | None = None,
) -> None:
    """Accept the release distribution or a simulator-only local build."""
    artifacts = document.get("artifacts") if isinstance(document, dict) else None
    if (
        isinstance(artifacts, list)
        and len(artifacts) == 1
        and isinstance(artifacts[0], dict)
        and artifacts[0].get("kind") == "simulator-only"
    ):
        validate_simulator_only_metadata(
            document, expected_luau_bytecode_bounds=expected_luau_bytecode_bounds
        )
    else:
        validate_distribution_metadata(
            document, expected_luau_bytecode_bounds=expected_luau_bytecode_bounds
        )


def validate_layout_oracle(document: object) -> None:
    if not isinstance(document, dict) or set(document) != {
        "schemaVersion",
        "dataModel",
        "types",
    }:
        raise ContractError("layout oracle has an incomplete or unknown schema")
    if document["schemaVersion"] != 1 or document["dataModel"] != "apple-lp64":
        raise ContractError("layout oracle must describe schema 1 Apple LP64")
    types = document["types"]
    if not isinstance(types, list) or not types:
        raise ContractError("layout oracle has no public value types")
    names = [record.get("name") for record in types if isinstance(record, dict)]
    if len(names) != len(types) or names != sorted(set(names)):
        raise ContractError("layout oracle type names are not unique and sorted")
    for record in types:
        if set(record) != {"name", "size", "alignment", "fields"}:
            raise ContractError("layout oracle has a malformed type record")
        if not isinstance(record["size"], int) or record["size"] <= 0:
            raise ContractError(f"{record['name']} has an invalid size")
        if not isinstance(record["alignment"], int) or record["alignment"] <= 0:
            raise ContractError(f"{record['name']} has an invalid alignment")
        fields = record["fields"]
        if not isinstance(fields, list) or not fields:
            raise ContractError(f"{record['name']} has no field layout")
        field_names = [field.get("name") for field in fields if isinstance(field, dict)]
        offsets = [field.get("offset") for field in fields if isinstance(field, dict)]
        if (
            len(field_names) != len(fields)
            or len(set(field_names)) != len(fields)
            or not all(isinstance(offset, int) and offset >= 0 for offset in offsets)
            or offsets != sorted(offsets)
        ):
            raise ContractError(f"{record['name']} field offsets are malformed")
        if any(set(field) != {"name", "offset"} for field in fields):
            raise ContractError(f"{record['name']} has a malformed field record")


def validate_size_report(report: object, budgets: object, *, release: bool) -> None:
    report_keys = {
        "schemaVersion",
        "baseline",
        "artifacts",
        "deltasFromBaseline",
    }
    if not isinstance(report, dict) or set(report) != report_keys:
        raise ContractError("size report has an incomplete or unknown schema")
    if report["schemaVersion"] != 2:
        raise ContractError("size report must use schema 2")
    baseline = report["baseline"]
    if not isinstance(baseline, dict) or set(baseline) != {
        "releaseTag",
        "sourceRevision",
        "sizeReportSha256",
        "artifacts",
    }:
        raise ContractError("size report has malformed baseline identity")
    if baseline["releaseTag"] != "apple-runtime-v0.4.0":
        raise ContractError("size baseline is not the immutable v0.4.0 release")
    if re.fullmatch(r"[0-9a-f]{40}", baseline["sourceRevision"] or "") is None:
        raise ContractError("size baseline has malformed source identity")
    if SHA256.fullmatch(baseline["sizeReportSha256"] or "") is None:
        raise ContractError("size baseline has malformed report identity")
    try:
        immutable_baseline_bytes = IMMUTABLE_V04_BASELINE_PATH.read_bytes()
        immutable_baseline_document = json.loads(immutable_baseline_bytes)
    except (OSError, json.JSONDecodeError) as error:
        raise ContractError(f"immutable v0.4.0 size baseline is unreadable: {error}") from error
    if (
        hashlib.sha256(immutable_baseline_bytes).hexdigest()
        != IMMUTABLE_V04_BASELINE_DOCUMENT_SHA256
    ):
        raise ContractError("immutable v0.4.0 size baseline document was modified")
    expected_baseline = {
        key: immutable_baseline_document.get(key)
        for key in ("releaseTag", "sourceRevision", "sizeReportSha256", "artifacts")
    }
    if baseline != expected_baseline:
        raise ContractError("size report does not use the immutable v0.4.0 size baseline")
    metric_keys = {
        "compressedBytes",
        "expandedBytes",
        "representativeLinkedBytes",
        "sliceBytes",
    }
    scalar_metric_keys = {"compressedBytes", "expandedBytes"}
    mapped_metric_keys = {"representativeLinkedBytes", "sliceBytes"}

    def validate_artifacts(artifacts: object, label: str) -> None:
        if not isinstance(artifacts, dict) or set(artifacts) != {"full-apple", "ios-only"}:
            raise ContractError(f"{label} must contain both distribution artifacts")
        for kind, metrics in artifacts.items():
            if not isinstance(metrics, dict) or set(metrics) != metric_keys:
                raise ContractError(f"{label}.{kind} size record is malformed")
            if not all(
                isinstance(metrics[key], int) and metrics[key] >= 0
                for key in scalar_metric_keys
            ):
                raise ContractError(f"{label}.{kind} has an invalid byte measurement")
            for metric in mapped_metric_keys:
                if (
                    not isinstance(metrics[metric], dict)
                    or not metrics[metric]
                    or not all(
                        isinstance(name, str)
                        and name
                        and isinstance(value, int)
                        and value >= 0
                        for name, value in metrics[metric].items()
                    )
                ):
                    raise ContractError(f"{label}.{kind} has malformed {metric}")
            expected_targets = FULL_APPLE_TARGETS if kind == "full-apple" else IOS_TARGETS
            if set(metrics["sliceBytes"]) != expected_targets:
                raise ContractError(f"{label}.{kind} has the wrong slice target set")

    validate_artifacts(baseline["artifacts"], "baseline")
    validate_artifacts(report["artifacts"], "current")

    deltas = report["deltasFromBaseline"]
    if not isinstance(deltas, dict) or set(deltas) != {"full-apple", "ios-only"}:
        raise ContractError("size report has malformed before/after deltas")
    for kind, current in report["artifacts"].items():
        before = baseline["artifacts"][kind]
        delta = deltas[kind]
        if not isinstance(delta, dict) or set(delta) != metric_keys:
            raise ContractError(f"{kind} before/after delta is malformed")
        for metric in scalar_metric_keys:
            if delta[metric] != current[metric] - before[metric]:
                raise ContractError(f"{kind}.{metric} before/after delta is incorrect")
        for metric in mapped_metric_keys:
            if not isinstance(delta[metric], dict) or set(delta[metric]) != set(current[metric]):
                raise ContractError(f"{kind}.{metric} before/after delta labels differ")
            for label, value in current[metric].items():
                if delta[metric][label] != value - before[metric][label]:
                    raise ContractError(
                        f"{kind}.{metric}.{label} before/after delta is incorrect"
                    )

    if not isinstance(budgets, dict) or set(budgets) != {
        "schemaVersion",
        "mode",
        "maximums",
    } or budgets["schemaVersion"] != 1:
        raise ContractError("size budgets have an incomplete or unknown schema")
    if budgets["mode"] == "candidate" and budgets["maximums"] is None:
        if release:
            raise ContractError("release size budgets have not been frozen")
        return
    if budgets["mode"] != "release" or not isinstance(budgets["maximums"], dict):
        raise ContractError("size budgets have an invalid mode")
    if set(budgets["maximums"]) != {"full-apple", "ios-only"}:
        raise ContractError("size budgets must cover both distribution artifacts")
    for kind, measured in report["artifacts"].items():
        maximum = budgets["maximums"][kind]
        if not isinstance(maximum, dict) or set(maximum) != metric_keys:
            raise ContractError(f"{kind} size budget is malformed")
        for metric in scalar_metric_keys:
            limit = maximum[metric]
            if not isinstance(limit, int) or limit < 0:
                raise ContractError(f"{kind}.{metric} budget is invalid")
            if measured[metric] > limit:
                raise ContractError(
                    f"{kind}.{metric} exceeds budget: {measured[metric]} > {limit}"
                )
        for metric in mapped_metric_keys:
            if not isinstance(maximum[metric], dict) or set(maximum[metric]) != set(
                measured[metric]
            ):
                raise ContractError(f"{kind}.{metric} budget label set differs")
            for label, value in measured[metric].items():
                limit = maximum[metric][label]
                if not isinstance(limit, int) or value > limit:
                    raise ContractError(f"{kind}.{metric}.{label} exceeds budget")


def validate_build_inputs(document: object, encoded: bytes, expected_hash: str) -> None:
    if not isinstance(document, dict) or set(document) != BUILD_INPUT_KEYS:
        raise ContractError("build-input manifest has an incomplete or unknown schema")
    if (
        isinstance(document["schemaVersion"], bool)
        or document["schemaVersion"] != 3
    ):
        raise ContractError("build-input manifest schemaVersion must be exactly 3")
    _validate_luau_bytecode_version_bounds(document)
    root_package = document["rootPackage"]
    features = document["features"]
    if root_package != SHIPPING_ROOT_PACKAGE:
        raise ContractError(
            f"build-input manifest root package must be exactly {SHIPPING_ROOT_PACKAGE}"
        )
    if (
        not isinstance(features, list)
        or not features
        or features != sorted(set(features))
        or not all(isinstance(feature, str) and feature for feature in features)
    ):
        raise ContractError("build-input manifest has a malformed feature set")
    if features != SHIPPING_FEATURES:
        raise ContractError(
            "build-input manifest feature set must be exactly "
            + ",".join(SHIPPING_FEATURES)
        )
    targets = document["targets"]
    if not isinstance(targets, list) or set(targets) != BUILD_TARGETS or targets != sorted(targets):
        raise ContractError("build-input manifest does not cover the exact Apple target set")
    configuration = document["configuration"]
    if not isinstance(configuration, dict) or set(configuration) != {
        "buildProfile",
        "buildEnvironment",
        "buildSystem",
        "bazel",
        "bazelTarget",
        "bazelPlatforms",
        "minimumIOSVersion",
        "minimumMacOSVersion",
        "rustToolchain",
        "rustc",
        "rustLibraries",
        "toolBinaries",
        "sdk",
        "xcode",
    }:
        raise ContractError("build-input manifest has incomplete toolchain configuration")
    if not all(
        isinstance(value, str) and value
        for key, value in configuration.items()
        if key
        not in {"buildEnvironment", "rustLibraries", "sdk", "toolBinaries", "xcode", "bazelPlatforms"}
    ):
        raise ContractError("build-input manifest has an empty toolchain value")
    if (
        configuration["buildSystem"] != "bazel"
        or configuration["bazel"] != "bazel 9.3.0"
        or configuration["bazelTarget"] != "//crates/nux-apple-product-extension:nux-apple-product-extension__apple__staticlib"
        or configuration["bazelPlatforms"] != {target: f"//bazel/platforms:{target}" for target in BUILD_TARGETS}
        or configuration["rustToolchain"] != "1.94.1"
        or configuration["buildProfile"] != "release-apple"
        or not configuration["rustc"].startswith("rustc 1.94.1 ")
    ):
        raise ContractError("build-input manifest does not describe the pinned direct Bazel release")
    if configuration["buildEnvironment"] != {}:
        raise ContractError("build-input manifest contains forbidden environment overrides")
    if (
        not isinstance(configuration["toolBinaries"], dict)
        or not configuration["toolBinaries"]
        or not all(
            isinstance(role, str)
            and role
            and isinstance(digest, str)
            and SHA256.fullmatch(digest) is not None
            for role, digest in configuration["toolBinaries"].items()
        )
    ):
        raise ContractError("build-input manifest has malformed tool-binary provenance")
    if (
        not isinstance(configuration["rustLibraries"], dict)
        or not configuration["rustLibraries"]
        or not all(
            isinstance(target, str)
            and target
            and isinstance(digest, str)
            and SHA256.fullmatch(digest) is not None
            for target, digest in configuration["rustLibraries"].items()
        )
    ):
        raise ContractError("build-input manifest has malformed Rust-library provenance")
    if not isinstance(configuration["sdk"], dict) or set(configuration["sdk"]) != {
        "iphoneOS",
        "iphoneSimulator",
        "macOS",
    }:
        raise ContractError("build-input manifest has incomplete SDK provenance")
    if not isinstance(configuration["xcode"], dict) or set(configuration["xcode"]) != {
        "build",
        "version",
    }:
        raise ContractError("build-input manifest has incomplete Xcode provenance")

    files = document["files"]
    if not isinstance(files, list) or not files:
        raise ContractError("build-input manifest has no file inputs")
    paths: list[str] = []
    for record in files:
        if not isinstance(record, dict) or set(record) != {"kind", "path", "sha256"}:
            raise ContractError("build-input manifest has a malformed file record")
        path = record["path"]
        if not isinstance(path, str) or not path or path.startswith("/") or ".." in pathlib.PurePosixPath(path).parts:
            raise ContractError("build-input manifest has an unsafe file path")
        if not isinstance(record["kind"], str) or not record["kind"]:
            raise ContractError("build-input manifest has an empty file classification")
        if (
            not isinstance(record["sha256"], str)
            or SHA256.fullmatch(record["sha256"]) is None
        ):
            raise ContractError("build-input manifest has a malformed file hash")
        paths.append(path)
    if paths != sorted(set(paths)):
        raise ContractError("build-input manifest file paths are not unique and sorted")
    if LUAU_BYTECODE_VERSION_SOURCE not in paths:
        raise ContractError(
            f"build-input manifest is missing required Luau source {LUAU_BYTECODE_VERSION_SOURCE}"
        )

    packages = document["packages"]
    if not isinstance(packages, list) or not packages:
        raise ContractError("build-input manifest has no dependency closure")
    shipping_roots = 0
    for package in packages:
        if not isinstance(package, dict) or set(package) != {
            "checksum",
            "lockEntryHash",
            "manifestPath",
            "name",
            "resolvedSourceHash",
            "source",
            "targets",
            "version",
        }:
            raise ContractError("build-input manifest has a malformed package record")
        if not all(isinstance(package[key], str) and package[key] for key in ("name", "version")):
            raise ContractError("build-input manifest has an unnamed dependency")
        if package["name"] in RETIRED_PACKAGES:
            raise ContractError(
                f"build-input manifest contains retired package {package['name']}"
            )
        if (
            package["name"] in FORBIDDEN_COMPILER_PACKAGES
            and isinstance(package.get("targets"), dict)
            and any(target != "host" for target in package["targets"])
        ):
            raise ContractError(
                f"build-input manifest links forbidden compiler package {package['name']} into a shipping target"
            )
        if package["name"] == SHIPPING_ROOT_PACKAGE:
            shipping_roots += 1
        if package["source"] is None:
            if not isinstance(package["manifestPath"], str) or not package["manifestPath"]:
                raise ContractError("local dependency is missing its manifest path")
        elif not isinstance(package["source"], str) or not package["source"]:
            raise ContractError("dependency source is malformed")
        else:
            if package["source"].startswith("registry+") and (
                not isinstance(package["checksum"], str)
                or SHA256.fullmatch(package["checksum"]) is None
            ):
                raise ContractError("registry dependency is missing its lockfile checksum")
            if (
                not isinstance(package["lockEntryHash"], str)
                or SHA256.fullmatch(package["lockEntryHash"]) is None
            ):
                raise ContractError("external dependency is missing its lock-entry hash")
            if (
                not isinstance(package["resolvedSourceHash"], str)
                or SHA256.fullmatch(package["resolvedSourceHash"]) is None
            ):
                raise ContractError("external dependency is missing its resolved-source hash")
        if package["source"] is None and package["resolvedSourceHash"] is not None:
            raise ContractError("local dependency has an unexpected resolved-source hash")
        if package["source"] is None and package["lockEntryHash"] is not None and (
            not isinstance(package["lockEntryHash"], str)
            or SHA256.fullmatch(package["lockEntryHash"]) is None
        ):
            raise ContractError("local dependency has a malformed lock-entry hash")
        package_targets = package["targets"]
        if (
            not isinstance(package_targets, dict)
            or not package_targets
            or not set(package_targets) <= BUILD_TARGETS | {"host"}
        ):
            raise ContractError("dependency has an invalid target closure")
    if shipping_roots != 1:
        raise ContractError(
            f"build-input manifest must contain exactly one {SHIPPING_ROOT_PACKAGE} package"
        )

    canonical = (json.dumps(document, sort_keys=True, separators=(",", ":")) + "\n").encode()
    if canonical != encoded:
        raise ContractError("build-input manifest is not canonical JSON")
    if SHA256.fullmatch(expected_hash) is None:
        raise ContractError("expected build-input hash is malformed")
    if hashlib.sha256(encoded).hexdigest() != expected_hash:
        raise ContractError("build-input manifest does not match buildInputsHash")


def _load_json(path: pathlib.Path) -> object:
    try:
        with path.open(encoding="utf-8") as source:
            return json.load(source)
    except (OSError, UnicodeError, json.JSONDecodeError) as error:
        raise ContractError(f"cannot read {path}: {error}") from error


def qualify_release_metadata(
    path: pathlib.Path,
    release_revision: str,
    *,
    expected_luau_bytecode_bounds: tuple[int, int] | None = None,
) -> None:
    document = _load_json(path)
    validate_distribution_metadata(
        document, expected_luau_bytecode_bounds=expected_luau_bytecode_bounds
    )
    if re.fullmatch(r"[0-9a-f]{40}", release_revision) is None:
        raise ContractError("release revision is not an exact clean source identity")
    assert isinstance(document, dict)
    document["releaseRevision"] = release_revision
    encoded = (json.dumps(document, indent=2) + "\n").encode()
    temporary_path: pathlib.Path | None = None
    try:
        with tempfile.NamedTemporaryFile(
            prefix=f".{path.name}.", dir=path.parent, delete=False
        ) as destination:
            destination.write(encoded)
            temporary_path = pathlib.Path(destination.name)
        temporary_path.replace(path)
    except OSError as error:
        raise ContractError(f"cannot qualify release metadata {path}: {error}") from error
    finally:
        if temporary_path is not None:
            temporary_path.unlink(missing_ok=True)


def main(arguments: list[str]) -> int:
    if len(arguments) in {1, 3} and arguments[0] == "luau-bytecode-bounds":
        if len(arguments) == 3:
            if arguments[1] != "--repo-root":
                raise ContractError("luau-bytecode-bounds accepts only --repo-root <path>")
            repo_root = pathlib.Path(arguments[2]).resolve()
        else:
            repo_root = REPO_ROOT
        version_min, version_max = luau_bytecode_version_bounds(repo_root)
        print(
            json.dumps(
                {
                    "luauBytecodeVersionMin": version_min,
                    "luauBytecodeVersionMax": version_max,
                },
                sort_keys=True,
            )
        )
        return 0
    if len(arguments) == 3 and arguments[0] == "release":
        qualify_release_metadata(
            pathlib.Path(arguments[1]),
            arguments[2],
            expected_luau_bytecode_bounds=luau_bytecode_version_bounds(REPO_ROOT),
        )
        return 0
    if len(arguments) >= 4 and arguments[0] == "symbol-partitions":
        try:
            exported = pathlib.Path(arguments[1]).read_text(encoding="utf-8")
            manifests = {}
            for specification in arguments[2:]:
                name, separator, path = specification.partition("=")
                if not separator or not name or not path:
                    raise ContractError(
                        "symbol partition must be named as NAME=/path/to/manifest"
                    )
                manifests[name] = pathlib.Path(path).read_text(encoding="utf-8")
        except (OSError, UnicodeError) as error:
            raise ContractError(f"cannot read symbol partition inputs: {error}") from error
        validate_symbol_partitions(manifests, exported)
        return 0
    if len(arguments) >= 4 and arguments[0] == "header-symbols":
        try:
            header = pathlib.Path(arguments[1]).read_text(encoding="utf-8")
            manifests = {}
            for specification in arguments[2:]:
                name, separator, path = specification.partition("=")
                if not separator or not name or not path:
                    raise ContractError(
                        "header symbol partition must be named as NAME=/path/to/manifest"
                    )
                manifests[name] = pathlib.Path(path).read_text(encoding="utf-8")
        except (OSError, UnicodeError) as error:
            raise ContractError(f"cannot read header symbol inputs: {error}") from error
        validate_header_symbol_partitions(header, manifests)
        return 0
    if len(arguments) == 2 and arguments[0] == "compiler-free":
        try:
            nm_output = pathlib.Path(arguments[1]).read_text(encoding="utf-8")
        except (OSError, UnicodeError) as error:
            raise ContractError(f"cannot read compiler-free symbol list: {error}") from error
        validate_compiler_free(nm_output)
        return 0
    if len(arguments) == 5 and arguments[0] == "slice-provenance":
        strings_path = pathlib.Path(arguments[1])
        metadata_path = pathlib.Path(arguments[2])
        inputs_path = pathlib.Path(arguments[3])
        try:
            strings_output = strings_path.read_text(encoding="utf-8")
            metadata = _load_json(metadata_path)
            inputs_encoded = inputs_path.read_bytes()
            inputs = json.loads(inputs_encoded)
        except (OSError, UnicodeError, json.JSONDecodeError) as error:
            raise ContractError(f"cannot read slice provenance inputs: {error}") from error
        validate_artifact_set(metadata)
        validate_build_inputs(inputs, inputs_encoded, metadata.get("buildInputsHash", ""))
        expected_bounds = _shared_expected_bounds_for_build_inputs(
            metadata,
            inputs,
            REPO_ROOT,
            error_cls=ContractError,
        )
        validate_slice_provenance(
            strings_output,
            metadata,
            inputs,
            arguments[4],
            expected_luau_bytecode_bounds=expected_bounds,
        )
        return 0
    if len(arguments) in {2, 3} and arguments[0] == "distribution":
        if len(arguments) == 3 and arguments[2] != "--match-checkout":
            raise ContractError("distribution accepts only the optional --match-checkout flag")
        expected_bounds = (
            luau_bytecode_version_bounds(REPO_ROOT) if len(arguments) == 3 else None
        )
        validate_distribution_metadata(
            _load_json(pathlib.Path(arguments[1])),
            expected_luau_bytecode_bounds=expected_bounds,
        )
        return 0
    if len(arguments) in {2, 3} and arguments[0] == "simulator-only":
        if len(arguments) == 3 and arguments[2] != "--match-checkout":
            raise ContractError("simulator-only accepts only the optional --match-checkout flag")
        expected_bounds = (
            luau_bytecode_version_bounds(REPO_ROOT) if len(arguments) == 3 else None
        )
        validate_simulator_only_metadata(
            _load_json(pathlib.Path(arguments[1])),
            expected_luau_bytecode_bounds=expected_bounds,
        )
        return 0
    if len(arguments) == 2 and arguments[0] == "layout":
        validate_layout_oracle(_load_json(pathlib.Path(arguments[1])))
        return 0
    if len(arguments) in {3, 4} and arguments[0] == "sizes":
        if len(arguments) == 4 and arguments[3] != "--release":
            raise ContractError("sizes accepts only the optional --release flag")
        validate_size_report(
            _load_json(pathlib.Path(arguments[1])),
            _load_json(pathlib.Path(arguments[2])),
            release=len(arguments) == 4,
        )
        return 0
    if len(arguments) == 3 and arguments[0] == "inputs":
        path = pathlib.Path(arguments[1])
        try:
            encoded = path.read_bytes()
            document = json.loads(encoded)
        except (OSError, UnicodeError, json.JSONDecodeError) as error:
            raise ContractError(f"cannot read {path}: {error}") from error
        validate_build_inputs(document, encoded, arguments[2])
        return 0
    raise ContractError(
        "usage: apple_runtime_contract.py "
        "luau-bytecode-bounds [--repo-root <path>] | "
        "release <artifact.json> <revision> | "
        "inputs <BUILD_INPUTS.json> <sha256> | "
        "symbol-partitions <nm-output> NAME=<manifest>... | "
        "header-symbols <header> NAME=<manifest>... | "
        "compiler-free <nm-output> | "
        "slice-provenance <strings> <artifact-set.json> <BUILD_INPUTS.json> <target> | "
        "distribution <artifact-set.json> [--match-checkout] | "
        "simulator-only <artifact-set.json> [--match-checkout] | "
        "layout <layout.json> | "
        "sizes <report.json> <budgets.json> [--release]"
    )


if __name__ == "__main__":
    try:
        raise SystemExit(main(sys.argv[1:]))
    except ContractError as error:
        raise SystemExit(f"apple-runtime-contract: {error}") from error
