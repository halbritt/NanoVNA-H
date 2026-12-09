"""Scratch-copy Rust builder, libgcc linker/verifier, and disassembly ABI check.

Never reads or modifies the working tree's rust/ or tests/reference-c/. All
source trees come from `git archive` into a scratch directory under ~/.cache.
"""

import hashlib
import os
import re
import shutil
import subprocess
from pathlib import Path

# Expected MANIFEST.json SHA-256 for known pinned fixture commits; enforced in
# extract_fixtures_and_judge so silent manifest drift fails immediately.
PINNED_MANIFEST_SHA256 = {
    "67baf7f2592cb48c0e58cbc53d912ec8dbe5cb6c": (
        "5db2b330431a9d12b940f02282cc56367a136c5b7064f7617379f04ecf2e48cb"
    ),
    "08d5f8c8e7f221389ff8f44f2e31bd741916c1d4": (
        "bd790c28f3e09dd496198a1d4585c070c8b0bf5970b4e74f1fb2ad37668978ff"
    ),
    "9c1b7047de552a834709cf7b3e630ea667aca7c4": (
        "acfb1ecb493038d442d62fdef7fecab31e930c90fa264eae373cd08245090a8e"
    ),
    "800d6c09d37047c18b9db40dca6fb5787c86da24": (
        "2bfa7fa6318908138ab9640e7d2b91c1db590af724a26df6fe89146feb64e074"
    ),
    "fa85aba154255e1ef9b5c14a7b306970e6384d89": (
        "2bfa7fa6318908138ab9640e7d2b91c1db590af724a26df6fe89146feb64e074"
    ),
}

TARGETS = {
    "F072": "thumbv6m-none-eabi",
    "F303": "thumbv7em-none-eabihf",
}

# Soft-float object files extracted from GNU Arm Embedded 8-2018-q4 libgcc.a
# for thumbv6m-none-eabi (matches baseline H.elf and ledger e1-arithmetic-rule).
LIBGCC_F072_OBJS = [
    "addsf3.o",
    "subsf3.o",
    "mulsf3.o",
    "divsf3.o",
    "fixsfsi.o",
    "floatsisf.o",
    "floatunsisf.o",
    "_fixunssfsi.o",
    "_arm_cmpsf2.o",
    "eqsf2.o",
    "gesf2.o",
    "lesf2.o",
    "unordsf2.o",
    "_clzsi2.o",
    "_floatdisf.o",
    "_floatundisf.o",
    "adddf3.o",
    "subdf3.o",
    "muldf3.o",
    "divdf3.o",
    "floatsidf.o",
    "floatunsidf.o",
    "truncdfsf2.o",
]

FLOAT_HELPER_RE = re.compile(
    r"^(__aeabi_(f|d|i2[fd]|ui2[fd]|l2[fd]|ul2[fd]|cfcmp|cdcmp)|__(add|sub|mul|div|eq|ne|ge|gt|le|lt|unord)[sd]f|__fix(uns)?[sd]f|__float(un)?[sd]i[sd]f|__truncdfsf2)"
)


def run_cmd(cmd, cwd=None, env=None):
    res = subprocess.run(
        cmd, cwd=cwd, env=env, text=True, capture_output=True
    )
    if res.returncode != 0:
        raise RuntimeError(
            f"command failed ({res.returncode}): {' '.join(map(str, cmd))}\n"
            f"stdout:\n{res.stdout}\nstderr:\n{res.stderr}"
        )
    return res.stdout


def git_rev_parse(repo, rev):
    return run_cmd(["git", "-C", str(repo), "rev-parse", "--verify", f"{rev}^{{commit}}"]).strip()


def archive_paths(repo, rev, paths, dest):
    dest = Path(dest)
    if dest.exists():
        shutil.rmtree(dest)
    dest.mkdir(parents=True, exist_ok=True)
    p1 = subprocess.Popen(
        ["git", "-C", str(repo), "archive", "--format=tar", rev, "--", *paths],
        stdout=subprocess.PIPE,
    )
    p2 = subprocess.Popen(["tar", "-x", "-C", str(dest)], stdin=p1.stdout)
    p1.stdout.close()
    rc2 = p2.wait()
    rc1 = p1.wait()
    if rc1 != 0 or rc2 != 0:
        raise RuntimeError(f"git archive {rev} failed (git={rc1}, tar={rc2})")
    return dest


def extract_fixtures_and_judge(repo, fixtures_rev, out_dir):
    """Extract rust/fixtures and tests/reference-c/py/{verify,fixture}.py unchanged."""
    sha = git_rev_parse(repo, fixtures_rev)
    root = archive_paths(
        repo,
        sha,
        [
            "rust/fixtures",
            "tests/reference-c/py/verify.py",
            "tests/reference-c/py/fixture.py",
        ],
        out_dir,
    )
    manifest = root / "rust/fixtures/MANIFEST.json"
    manifest_sha = hashlib.sha256(manifest.read_bytes()).hexdigest()
    expected_sha = PINNED_MANIFEST_SHA256.get(sha)
    if expected_sha is None:
        raise RuntimeError(
            f"unpinned fixtures revision {sha} (MANIFEST.json sha256={manifest_sha}); "
            f"add it to PINNED_MANIFEST_SHA256 in tests/target-emu/py/build.py"
        )
    if manifest_sha != expected_sha:
        raise RuntimeError(
            f"MANIFEST.json sha256 mismatch at {sha}: got {manifest_sha}, expected {expected_sha}"
        )
    return {
        "rev": sha,
        "root": root,
        "fixtures_dir": root / "rust/fixtures",
        "verify_py": root / "tests/reference-c/py/verify.py",
        "fixture_py": root / "tests/reference-c/py/fixture.py",
        "manifest_sha256": manifest_sha,
    }


def extract_libgcc_f072(arm_bin, dest_dir):
    """Extract thumbv6m libgcc soft-float objects and record their symbol sizes."""
    gcc = Path(arm_bin) / "arm-none-eabi-gcc"
    ar = Path(arm_bin) / "arm-none-eabi-ar"
    nm = Path(arm_bin) / "arm-none-eabi-nm"
    libgcc = run_cmd([str(gcc), "-mcpu=cortex-m0", "-mthumb", "-print-libgcc-file-name"]).strip()
    dest = Path(dest_dir)
    if dest.exists():
        shutil.rmtree(dest)
    dest.mkdir(parents=True, exist_ok=True)
    run_cmd([str(ar), "x", libgcc, *LIBGCC_F072_OBJS], cwd=dest)
    objs = [dest / name for name in LIBGCC_F072_OBJS]
    sym_sizes = {}
    for obj in objs:
        out = run_cmd([str(nm), "-S", "--defined-only", str(obj)])
        for line in out.splitlines():
            parts = line.split()
            if len(parts) == 4 and parts[2] in ("T", "t", "W", "w"):
                sym_sizes[parts[3]] = (int(parts[1], 16), obj.name)
    return libgcc, objs, sym_sizes


def _insert_shim_into_lockfile(lock_text):
    """Add only the local path-only vna-target-emu-shim package to Cargo.lock."""
    entry = (
        '\n[[package]]\n'
        'name = "vna-target-emu-shim"\n'
        'version = "0.1.0"\n'
        'dependencies = [\n'
        ' "vna-core",\n'
        ' "vna-hal",\n'
        ']\n'
    )
    anchor = '\n[[package]]\nname = "vna-sim"\n'
    if anchor in lock_text:
        idx = lock_text.index(anchor)
        return lock_text[:idx] + entry + lock_text[idx:]
    return lock_text + entry


def prepare_workspace(repo, rust_rev, shim_src_dir, ws_dir):
    """Extract rust/ from rust_rev into ws_dir and register target-emu-shim."""
    sha = git_rev_parse(repo, rust_rev)
    ws = archive_paths(repo, sha, ["rust"], ws_dir)
    rust_dir = ws / "rust"
    shim_dst = rust_dir / "target-emu-shim"
    shutil.copytree(shim_src_dir, shim_dst)

    cargo_toml = rust_dir / "Cargo.toml"
    toml_txt = cargo_toml.read_text(encoding="utf-8")
    if '"target-emu-shim"' not in toml_txt:
        new_toml, n = re.subn(
            r'(members\s*=\s*\[)',
            r'\1"target-emu-shim", ',
            toml_txt,
            count=1,
        )
        if n != 1:
            raise RuntimeError("could not add target-emu-shim to workspace members")
        cargo_toml.write_text(new_toml, encoding="utf-8")

    lock_path = rust_dir / "Cargo.lock"
    lock_txt = lock_path.read_text(encoding="utf-8")
    if 'name = "vna-target-emu-shim"' not in lock_txt:
        lock_path.write_text(_insert_shim_into_lockfile(lock_txt), encoding="utf-8")

    return sha, rust_dir


def verify_libgcc_symbols(elf_path, arm_bin, libgcc_sym_sizes, require_float_syms=False):
    """Prove every linked thumbv6m float helper came from libgcc, never compiler-builtins."""
    nm = Path(arm_bin) / "arm-none-eabi-nm"
    out = run_cmd([str(nm), "-S", "--defined-only", str(elf_path)])
    linked = {}
    bad_cb = []
    mismatched = []
    for line in out.splitlines():
        parts = line.split()
        if len(parts) < 3:
            continue
        name = parts[-1]
        size = int(parts[1], 16) if len(parts) == 4 else None
        if "compiler_builtins" in name and "float" in name:
            bad_cb.append(name)
        if FLOAT_HELPER_RE.match(name):
            if name not in libgcc_sym_sizes:
                mismatched.append(f"{name}: not in extracted libgcc set (size={size})")
            else:
                want_size, obj_name = libgcc_sym_sizes[name]
                if size != want_size:
                    mismatched.append(
                        f"{name}: ELF size 0x{size or 0:x} != libgcc {obj_name} size 0x{want_size:x}"
                    )
                else:
                    linked[name] = {"size": size, "object": obj_name}
    if bad_cb:
        raise RuntimeError(f"compiler_builtins float symbols leaked into {elf_path}: {bad_cb[:8]}")
    if mismatched:
        raise RuntimeError(f"libgcc float symbol mismatch in {elf_path}: {mismatched}")
    if require_float_syms and not linked:
        raise RuntimeError(f"expected libgcc float helpers in {elf_path}, found none")
    return linked


def inspect_disassembly_abi(
    elf_path, target, arm_bin, expected_syms, vfp_syms=("emu_sincosf", "emu_gamma_f072", "emu_gamma_f303")
):
    """Disassemble exported shim symbols and verify target ABI invariants."""
    objdump = Path(arm_bin) / "arm-none-eabi-objdump"
    dis = run_cmd([str(objdump), "-d", "--no-show-raw-insn", str(elf_path)])
    funcs = {}
    cur = None
    for line in dis.splitlines():
        m = re.match(r"^[0-9a-f]+\s+<([^>]+)>:$", line)
        if m:
            cur = m.group(1)
            funcs[cur] = []
        elif cur is not None and line.strip():
            funcs[cur].append(line.strip())

    vfp_re = re.compile(
        r"\b(vadd|vsub|vmul|vdiv|vmov|vldr|vstr|vldm\w*|vstm\w*|vcmp|vcvt|vpush|vpop|vabs|vneg|vfma)\b"
    )
    tail_re = re.compile(r"\bb\.[wn]\s+[0-9a-f]+\s+<([^>+]+)>")
    vfp_set = set(vfp_syms)
    checks = {}
    for sym in expected_syms:
        if sym not in funcs:
            raise RuntimeError(f"ABI check: symbol {sym} missing from {elf_path}")
        lines = list(funcs[sym])
        tail_target = None
        if lines:
            tm = tail_re.search(lines[-1])
            if tm and tm.group(1) in funcs:
                tail_target = tm.group(1)
        body = "\n".join(lines + (funcs[tail_target] if tail_target else []))
        has_vfp = bool(vfp_re.search(body))
        if target == "F072" and has_vfp:
            raise RuntimeError(f"ABI check: F072 {sym} unexpectedly contains VFP instructions")
        if target == "F303" and sym in vfp_set:
            if not has_vfp:
                raise RuntimeError(f"ABI check: F303 {sym} lacks VFP instructions")
        checks[sym] = {
            "insn_lines": len(lines),
            "tail_call": tail_target,
            "has_vfp": has_vfp,
            "preview": lines[:12],
        }
    return checks


def build_shim(
    repo,
    rust_rev,
    target,
    features,
    shim_src_dir,
    build_dir,
    arm_bin,
    require_float_syms=False,
):
    """Build vna-target-emu-shim for one (rust_rev, target, features) tuple."""
    triple = TARGETS[target]
    build_dir = Path(build_dir)
    sha, rust_dir = prepare_workspace(
        repo, rust_rev, shim_src_dir, build_dir / f"ws-{rust_rev}-{features}"
    )

    env = os.environ.copy()
    env["CARGO_TARGET_DIR"] = str(build_dir / f"cargo-{sha[:12]}-{features}")
    env.pop("RUSTUP_TOOLCHAIN", None)

    libgcc_info = None
    libgcc_sym_sizes = {}
    if target == "F072":
        libgcc_path, objs, libgcc_sym_sizes = extract_libgcc_f072(
            arm_bin, build_dir / "libgcc-f072"
        )
        env["EMU_EXTRA_OBJECTS"] = " ".join(str(o) for o in objs)
        libgcc_info = {"archive": libgcc_path, "objects": list(LIBGCC_F072_OBJS)}

    rustc_vv = run_cmd(["rustc", "-vV"], cwd=rust_dir, env=env).strip()
    if "release: 1.99.1" not in rustc_vv:
        raise RuntimeError(f"unexpected rustc version (expected 1.99.1):\n{rustc_vv}")

    cmd = [
        "cargo",
        "build",
        "--frozen",
        "--release",
        "--target",
        triple,
        "--package",
        "vna-target-emu-shim",
        "--features",
        features,
    ]
    run_cmd(cmd, cwd=rust_dir, env=env)
    elf = Path(env["CARGO_TARGET_DIR"]) / triple / "release" / "vna-target-emu-shim"
    if not elf.is_file():
        raise RuntimeError(f"built ELF missing: {elf}")

    linked_float = {}
    if target == "F072":
        linked_float = verify_libgcc_symbols(
            elf, arm_bin, libgcc_sym_sizes, require_float_syms=require_float_syms
        )
        libgcc_info["linked_symbols"] = linked_float
    else:
        libgcc_info = {
            "runtime": "hardware FPv4-SP (AAPCS-VFP hard-float); 64-bit __aeabi_l2f from Rust compiler-builtins, not libgcc"
        }

    return {
        "rust_rev": sha,
        "target": target,
        "triple": triple,
        "features": features,
        "elf": elf,
        "elf_sha256": hashlib.sha256(elf.read_bytes()).hexdigest(),
        "rustc_vv": rustc_vv,
        "float_runtime": libgcc_info,
        "profile": "release (opt-level=\"z\", lto=true, codegen-units=1, panic=\"abort\")",
    }
