#!/usr/bin/env python3
"""End-to-end & differential test suite for examples/ultramake vs /usr/bin/make."""

import os
import shutil
import subprocess
import sys
import tempfile

MAKE = "/usr/bin/make"
PASS = 0
FAIL = 0


def run_cmd(binary, args, cwd, env=None):
    full_env = os.environ.copy()
    # Keep deterministic environment without inherited MAKEFLAGS
    full_env.pop("MAKEFLAGS", None)
    full_env.pop("MFLAGS", None)
    full_env.pop("MAKELEVEL", None)
    if env:
        full_env.update(env)
    return subprocess.run(
        [binary] + args,
        cwd=cwd,
        env=full_env,
        capture_output=True,
        text=True,
        timeout=20,
    )


def check(name, cond, detail=""):
    global PASS, FAIL
    if cond:
        PASS += 1
        print(f"  [PASS] {name}")
    else:
        FAIL += 1
        print(f"  [FAIL] {name}: {detail}")


def diff_test(name, ultra_bin, makefile_text, args=None, files=None, env=None,
              makefile_name="Makefile", expect_rc=0, check_stdout=True,
              post_check=None):
    """Run identical workspace through both /usr/bin/make and ultramake and compare."""
    args = args or []
    files = files or {}
    with tempfile.TemporaryDirectory() as d_ref, tempfile.TemporaryDirectory() as d_ult:
        for d in (d_ref, d_ult):
            if makefile_text is not None:
                p = os.path.join(d, makefile_name)
                os.makedirs(os.path.dirname(p), exist_ok=True)
                with open(p, "w") as f:
                    f.write(makefile_text)
            for rel, content in files.items():
                p = os.path.join(d, rel)
                os.makedirs(os.path.dirname(p), exist_ok=True)
                with open(p, "w") as f:
                    f.write(content)
        r_ref = run_cmd(MAKE, args, cwd=d_ref, env=env)
        r_ult = run_cmd(ultra_bin, args, cwd=d_ult, env=env)

        ok = True
        errs = []
        if expect_rc is not None:
            if r_ult.returncode != expect_rc:
                ok = False
                errs.append(f"ult rc={r_ult.returncode} != expected {expect_rc} (stderr={r_ult.stderr!r})")
            if r_ref.returncode != expect_rc:
                ok = False
                errs.append(f"ref rc={r_ref.returncode} != expected {expect_rc}")
        else:
            if (r_ult.returncode == 0) != (r_ref.returncode == 0):
                ok = False
                errs.append(f"rc mismatch: ult={r_ult.returncode} vs ref={r_ref.returncode}")

        if check_stdout and r_ult.stdout != r_ref.stdout:
            ok = False
            errs.append(f"stdout mismatch:\n    ult: {r_ult.stdout!r}\n    ref: {r_ref.stdout!r}")

        if post_check is not None:
            p_ok, p_msg = post_check(d_ref, d_ult, r_ref, r_ult)
            if not p_ok:
                ok = False
                errs.append(p_msg)

        check(name, ok, "; ".join(errs))


def main():
    if len(sys.argv) < 2:
        print(f"Usage: {sys.argv[0]} <ultramake-binary>", file=sys.stderr)
        sys.exit(2)
    ultra_bin = os.path.abspath(sys.argv[1])
    if not os.path.exists(ultra_bin):
        print(f"Binary not found: {ultra_bin}", file=sys.stderr)
        sys.exit(2)

    print(f"Running ultramake test suite against {ultra_bin} (ref: {MAKE})...")

    # 1. Default first non-special target
    diff_test(
        "01_default_first_target",
        ultra_bin,
        ".PHONY: first second\nfirst:\n\techo hello_first\nsecond:\n\techo hello_second\n",
    )

    # 2. Explicit single target
    diff_test(
        "02_explicit_single_target",
        ultra_bin,
        ".PHONY: first second\nfirst:\n\techo hello_first\nsecond:\n\techo hello_second\n",
        args=["second"],
    )

    # 3. Multiple target arguments in order
    diff_test(
        "03_multi_target_cli",
        ultra_bin,
        ".PHONY: a b c\na:\n\techo A\nb:\n\techo B\nc:\n\techo C\n",
        args=["c", "a", "b"],
    )

    # 4. Multi-step linear DAG ordering
    diff_test(
        "04_multi_step_dag_ordering",
        ultra_bin,
        ".PHONY: a b c d\na: b\n\techo A\nb: c\n\techo B\nc: d\n\techo C\nd:\n\techo D\n",
    )

    # 5. Diamond dependency built ONCE
    diff_test(
        "05_diamond_dependency_once",
        ultra_bin,
        ".PHONY: top left right base\n"
        "top: left right\n\techo TOP\n"
        "left: base\n\techo LEFT\n"
        "right: base\n\techo RIGHT\n"
        "base:\n\techo BASE\n",
    )

    # 6. Shared dependency across multiple CLI targets built ONCE
    diff_test(
        "06_multi_cli_shared_dep_once",
        ultra_bin,
        ".PHONY: x y common\n"
        "x: common\n\techo X\n"
        "y: common\n\techo Y\n"
        "common:\n\techo COMMON\n",
        args=["x", "y"],
    )

    # 7. .PHONY target always runs even if file of same name exists
    diff_test(
        "07_phony_overrides_existing_file",
        ultra_bin,
        ".PHONY: clean\nclean:\n\techo cleaning\n",
        files={"clean": "existing file"},
    )

    # 8. Incremental skip on existing non-.PHONY file vs -B / --always-make
    with tempfile.TemporaryDirectory() as d_ref, tempfile.TemporaryDirectory() as d_ult:
        mf = "out.txt:\n\techo built > out.txt\n\tcat out.txt\n"
        for d in (d_ref, d_ult):
            with open(os.path.join(d, "Makefile"), "w") as f:
                f.write(mf)
        r1_ref = run_cmd(MAKE, [], d_ref)
        r1_ult = run_cmd(ultra_bin, [], d_ult)
        r2_ref = run_cmd(MAKE, [], d_ref)
        r2_ult = run_cmd(ultra_bin, [], d_ult)
        r3_ref = run_cmd(MAKE, ["-B"], d_ref)
        r3_ult = run_cmd(ultra_bin, ["-B"], d_ult)
        r4_ref = run_cmd(MAKE, ["--always-make"], d_ref)
        r4_ult = run_cmd(ultra_bin, ["--always-make"], d_ult)
        ok = (
            r1_ult.returncode == 0 and r1_ult.stdout == r1_ref.stdout
            and r2_ult.returncode == 0 and r2_ult.stdout == r2_ref.stdout
            and r3_ult.returncode == 0 and r3_ult.stdout == r3_ref.stdout
            and r4_ult.returncode == 0 and r4_ult.stdout == r4_ref.stdout
        )
        check(
            "08_incremental_skip_and_always_make_B",
            ok,
            f"r1={r1_ult.stdout!r}/{r1_ref.stdout!r}, r2={r2_ult.stdout!r}/{r2_ref.stdout!r}, "
            f"r3={r3_ult.stdout!r}/{r3_ref.stdout!r}, r4={r4_ult.stdout!r}/{r4_ref.stdout!r}",
        )

    # 9. Rebuilding a missing prerequisite forces dependent non-phony target to rebuild
    with tempfile.TemporaryDirectory() as d_ult:
        with open(os.path.join(d_ult, "Makefile"), "w") as f:
            f.write(
                "app: gen.txt\n\t@echo building_app\n\t@cp gen.txt app\n"
                "gen.txt:\n\t@echo building_gen\n\t@echo v2 > gen.txt\n"
            )
        # app exists, gen.txt does NOT exist -> gen.txt builds -> app MUST rebuild!
        with open(os.path.join(d_ult, "app"), "w") as f:
            f.write("old_v1\n")
        r = run_cmd(ultra_bin, [], d_ult)
        app_txt = open(os.path.join(d_ult, "app")).read()
        check(
            "09_prereq_rebuild_triggers_dependent",
            r.returncode == 0 and r.stdout == "building_gen\nbuilding_app\n" and app_txt == "v2\n",
            f"rc={r.returncode}, out={r.stdout!r}, app={app_txt!r}",
        )

    # 10. Variable assignment = (recursive) vs := (simple)
    diff_test(
        "10_var_recursive_vs_simple",
        ultra_bin,
        "A = first\n"
        "REC = $(A)_rec\n"
        "SIM := $(A)_sim\n"
        "A = second\n"
        ".PHONY: show\n"
        "show:\n\t@echo \"REC=$(REC) SIM=$(SIM)\"\n",
    )

    # 11. Conditional variable assignment ?= (Makefile + env)
    diff_test(
        "11_var_conditional_qeq",
        ultra_bin,
        "X = already\n"
        "X ?= fallback_x\n"
        "Y ?= fallback_y\n"
        "Z_ENV ?= fallback_z\n"
        ".PHONY: show\n"
        "show:\n\t@echo \"X=$(X) Y=$(Y) Z=$(Z_ENV)\"\n",
        env={"Z_ENV": "from_env"},
    )

    # 12. Append assignment += (recursive, simple, empty)
    diff_test(
        "12_var_append_peq",
        ultra_bin,
        "R = one\n"
        "R += $(TAIL)\n"
        "TAIL = two\n"
        "S := a\n"
        "S += $(TAIL)\n"
        "TAIL = three\n"
        "E =\n"
        "E += first\n"
        "E += second\n"
        "U += fresh\n"
        ".PHONY: show\n"
        "show:\n\t@echo \"R=[$(R)] S=[$(S)] E=[$(E)] U=[$(U)]\"\n",
    )

    # 13. CLI VAR=val overrides Makefile =, :=, ?=, +=
    diff_test(
        "13_cli_var_override",
        ultra_bin,
        "A = mf_a\n"
        "B := $(A)_derived\n"
        "A += ignored\n"
        "C ?= mf_c\n"
        ".PHONY: show\n"
        "show:\n\t@echo \"A=$(A) B=$(B) C=$(C)\"\n",
        args=["A=cli_a", "C=cli_c"],
    )

    # 14. Environment fallback vs Makefile override vs CLI override
    diff_test(
        "14_env_fallback_and_precedence",
        ultra_bin,
        "OVER = from_mf\n"
        "BOTH = from_mf\n"
        ".PHONY: show\n"
        "show:\n\t@echo \"ONLY=$(ONLY_ENV) OVER=$(OVER) BOTH=$(BOTH) UNDEF=[$(NO_SUCH_VAR)]\"\n",
        args=["BOTH=from_cli"],
        env={"ONLY_ENV": "env_val", "OVER": "env_over", "BOTH": "env_both"},
    )

    # 15. Brace ${VAR} and nested $(A_$(B)) variable expansion
    diff_test(
        "15_brace_and_nested_var_expansion",
        ultra_bin,
        "NAME = world\n"
        "KEY = PROD\n"
        "URL_PROD = https://prod.example\n"
        ".PHONY: show\n"
        "show:\n\t@echo \"hi ${NAME} -> $(URL_$(KEY))\"\n",
    )

    # 16. Automatic variables $@, $<, $^ (deduped), $$
    diff_test(
        "16_auto_vars_at_lt_caret_dollar",
        ultra_bin,
        ".PHONY: all p1 p2\n"
        "all: p1 p2 p1\n"
        "\t@echo \"at=$@ lt=$< caret=$^ dollar=$$\"\n"
        "p1:\n\t@true\n"
        "p2:\n\t@true\n",
    )

    # 17. Recipe prefix @ (silent)
    diff_test(
        "17_recipe_prefix_at_silent",
        ultra_bin,
        ".PHONY: t\nt:\n\techo loud\n\t@echo quiet\n\t@ echo quiet_space\n",
    )

    # 18. Recipe prefix - (ignore error)
    diff_test(
        "18_recipe_prefix_minus_ignore",
        ultra_bin,
        ".PHONY: t\nt:\n\t-false\n\techo survived\n",
    )

    # 19. Combined recipe prefixes @- and -@
    diff_test(
        "19_recipe_combined_prefixes",
        ultra_bin,
        ".PHONY: t\nt:\n\t@-false\n\t-@sh -c 'exit 7'\n\t@echo all_survived\n",
    )

    # 20. Failing recipe stops build immediately and exits non-zero
    diff_test(
        "20_failing_recipe_stops_build",
        ultra_bin,
        ".PHONY: top sub\n"
        "top: sub\n\techo should_not_run_top\n"
        "sub:\n\techo before_fail\n\tfalse\n\techo after_fail\n",
        expect_rc=2,
    )

    # 21. -n and --dry-run print expanded commands without executing
    def verify_no_file(d_ref, d_ult, r_ref, r_ult):
        if os.path.exists(os.path.join(d_ult, "created.txt")):
            return False, "dry-run executed side-effect recipe!"
        return True, ""

    diff_test(
        "21a_dry_run_short_n",
        ultra_bin,
        "MSG = hello\n"
        ".PHONY: all\n"
        "all:\n\t@echo $(MSG)\n\t-touch created.txt\n",
        args=["-n"],
        post_check=verify_no_file,
    )
    diff_test(
        "21b_dry_run_long",
        ultra_bin,
        "MSG = hello\n"
        ".PHONY: all\n"
        "all:\n\t@echo $(MSG)\n\ttouch created.txt\n",
        args=["--dry-run"],
        post_check=verify_no_file,
    )

    # 22. -s and --silent suppress echoing and up-to-date messages
    diff_test(
        "22a_silent_short_s",
        ultra_bin,
        ".PHONY: all\nall:\n\techo line1\n\techo line2\n",
        args=["-s"],
    )
    diff_test(
        "22b_silent_long_and_uptodate",
        ultra_bin,
        "done.txt:\n\techo nope\n",
        files={"done.txt": "exists"},
        args=["--silent"],
    )

    # 23. -f custom Makefile + lowercase default `makefile`
    diff_test(
        "23a_custom_file_f",
        ultra_bin,
        ".PHONY: build\nbuild:\n\techo from_custom\n",
        makefile_name="custom.mk",
        args=["-f", "custom.mk"],
    )
    diff_test(
        "23b_lowercase_default_makefile",
        ultra_bin,
        ".PHONY: build\nbuild:\n\techo from_lowercase\n",
        makefile_name="makefile",
    )

    # 24. -C directory (single and chained)
    with tempfile.TemporaryDirectory() as d_ref, tempfile.TemporaryDirectory() as d_ult:
        for d in (d_ref, d_ult):
            sub = os.path.join(d, "sub", "inner")
            os.makedirs(sub)
            with open(os.path.join(sub, "Makefile"), "w") as f:
                f.write(
                    ".PHONY: check_dir\n"
                    "check_dir: data.txt\n"
                    "\t@cat data.txt\n"
                    "\t@echo made > stamp.txt\n"
                )
            with open(os.path.join(sub, "data.txt"), "w") as f:
                f.write("inside_inner\n")
        r_ref = run_cmd(MAKE, ["-C", "sub", "-C", "inner"], cwd=d_ref)
        r_ult = run_cmd(ultra_bin, ["-C", "sub", "-C", "inner"], cwd=d_ult)
        stamp_ok = os.path.exists(os.path.join(d_ult, "sub", "inner", "stamp.txt"))
        check(
            "24_change_dir_C_chained",
            r_ult.returncode == 0 and r_ult.stdout == r_ref.stdout and stamp_ok,
            f"rc={r_ult.returncode}, ult={r_ult.stdout!r}, ref={r_ref.stdout!r}, stamp={stamp_ok}",
        )

    # 25. Comments, blank lines, and line continuations \
    diff_test(
        "25_comments_blanks_continuations",
        ultra_bin,
        "# Leading comment\n"
        "ITEMS = alpha \\\n"
        "        beta \\\n"
        "        gamma # trailing comment\n"
        "\n"
        ".PHONY: all dep1 dep2\n"
        "all: dep1 \\\n"
        "     dep2\n"
        "# comment inside recipe block\n"
        "\t@echo items=$(ITEMS)\n"
        "\n"
        "\techo continued \\\n"
        "\tline\n"
        "dep1:\n\t@echo d1\n"
        "dep2:\n\t@echo d2\n",
    )

    # 26. Multi-target rule, split rules adding prereqs, and inline `; recipe`
    diff_test(
        "26_multi_target_split_and_inline_recipe",
        ultra_bin,
        ".PHONY: all t1 t2\n"
        "all: t1 t2 ; @echo inline_all prereqs=$^\n"
        "t1 t2: common.txt\n"
        "\t@echo built $@ from $<\n"
        "t1: extra.txt\n",
        files={"common.txt": "c", "extra.txt": "e"},
    )

    # 27. Circular dependency detection (direct, 3-cycle, self-cycle) -> exits 2
    for label, mf in [
        ("27a_cycle_2node", ".PHONY: a b\na: b\n\t@echo a\nb: a\n\t@echo b\n"),
        ("27b_cycle_3node", ".PHONY: a b c\na: b\n\t@echo a\nb: c\n\t@echo b\nc: a\n\t@echo c\n"),
        ("27c_cycle_self", ".PHONY: loop\nloop: loop\n\t@echo loop\n"),
    ]:
        with tempfile.TemporaryDirectory() as d:
            with open(os.path.join(d, "Makefile"), "w") as f:
                f.write(mf)
            r = run_cmd(ultra_bin, [], cwd=d)
            check(
                label,
                r.returncode == 2 and "Circular" in r.stderr,
                f"rc={r.returncode}, stderr={r.stderr!r}",
            )

    # 28. Missing target & missing prerequisite errors -> exits 2
    with tempfile.TemporaryDirectory() as d:
        with open(os.path.join(d, "Makefile"), "w") as f:
            f.write(".PHONY: ok\nok: nonexistent_dep\n\t@echo ok\n")
        r1 = run_cmd(ultra_bin, ["no_such_target"], cwd=d)
        r2 = run_cmd(ultra_bin, ["ok"], cwd=d)
        check(
            "28_missing_target_and_prereq_error",
            r1.returncode == 2 and r2.returncode == 2
            and "No rule to make target" in r1.stderr
            and "No rule to make target" in r2.stderr,
            f"r1=({r1.returncode},{r1.stderr!r}) r2=({r2.returncode},{r2.stderr!r})",
        )

    # 29. Missing Makefile error (default and -f) -> exits 2
    with tempfile.TemporaryDirectory() as d:
        r1 = run_cmd(ultra_bin, [], cwd=d)
        r2 = run_cmd(ultra_bin, ["-f", "missing.mk"], cwd=d)
        check(
            "29_missing_makefile_error",
            r1.returncode == 2 and r2.returncode == 2 and len(r1.stderr) > 0 and len(r2.stderr) > 0,
            f"r1=({r1.returncode},{r1.stderr!r}) r2=({r2.returncode},{r2.stderr!r})",
        )

    # 30. Real C compilation DAG: cc -c -> link -> run + incremental + partial rebuild + -B + -n
    with tempfile.TemporaryDirectory() as d:
        with open(os.path.join(d, "mathlib.h"), "w") as f:
            f.write("int add_nums(int a, int b);\n")
        with open(os.path.join(d, "mathlib.c"), "w") as f:
            f.write('#include "mathlib.h"\nint add_nums(int a, int b) { return a + b; }\n')
        with open(os.path.join(d, "main.c"), "w") as f:
            f.write(
                '#include <stdio.h>\n#include "mathlib.h"\n'
                'int main(void) { printf("%d + %d = %d\\n", 42, 58, add_nums(42, 58)); return 0; }\n'
            )
        with open(os.path.join(d, "Makefile"), "w") as f:
            f.write(
                "CC = cc\n"
                "CFLAGS = -O2 -Wall\n"
                "OBJS = mathlib.o main.o\n"
                "\n"
                ".PHONY: test clean\n"
                "app: $(OBJS)\n"
                "\t$(CC) $^ -o $@\n"
                "mathlib.o: mathlib.c mathlib.h\n"
                "\t$(CC) $(CFLAGS) -c $< -o $@\n"
                "main.o: main.c mathlib.h\n"
                "\t$(CC) $(CFLAGS) -c $< -o $@\n"
                "test: app\n"
                "\t@./app\n"
                "clean:\n"
                "\trm -f $(OBJS) app\n"
            )

        # (a) -n dry-run prints exact commands without creating files
        r_dry = run_cmd(ultra_bin, ["-n", "app"], cwd=d)
        dry_ok = (
            r_dry.returncode == 0
            and "cc -O2 -Wall -c mathlib.c -o mathlib.o" in r_dry.stdout
            and "cc -O2 -Wall -c main.c -o main.o" in r_dry.stdout
            and "cc mathlib.o main.o -o app" in r_dry.stdout
            and not os.path.exists(os.path.join(d, "app"))
        )

        # (b) Full build + run via `test`
        r_build = run_cmd(ultra_bin, ["test"], cwd=d)
        build_ok = (
            r_build.returncode == 0
            and "42 + 58 = 100\n" in r_build.stdout
            and os.path.exists(os.path.join(d, "app"))
        )

        # (c) Second `app` run is incremental skip (up to date)
        r_inc = run_cmd(ultra_bin, ["app"], cwd=d)
        inc_ok = r_inc.returncode == 0 and "is up to date." in r_inc.stdout

        # (d) Partial rebuild: remove mathlib.o -> rebuilds mathlib.o and links app, skips main.o!
        os.remove(os.path.join(d, "mathlib.o"))
        r_part = run_cmd(ultra_bin, ["app"], cwd=d)
        part_ok = (
            r_part.returncode == 0
            and "cc -O2 -Wall -c mathlib.c -o mathlib.o" in r_part.stdout
            and "main.c" not in r_part.stdout
            and "cc mathlib.o main.o -o app" in r_part.stdout
        )

        # (e) -B forces full rebuild of both .o and app
        r_force = run_cmd(ultra_bin, ["-B", "app"], cwd=d)
        force_ok = (
            r_force.returncode == 0
            and "mathlib.c" in r_force.stdout
            and "main.c" in r_force.stdout
            and "cc mathlib.o main.o -o app" in r_force.stdout
        )

        # (f) clean removes artifacts
        r_clean = run_cmd(ultra_bin, ["clean"], cwd=d)
        clean_ok = r_clean.returncode == 0 and not os.path.exists(os.path.join(d, "app"))

        check(
            "30_real_c_compilation_dag",
            dry_ok and build_ok and inc_ok and part_ok and force_ok and clean_ok,
            f"dry={dry_ok} build={build_ok} inc={inc_ok} part={part_ok} force={force_ok} clean={clean_ok}",
        )

    print(f"\nSUMMARY: {PASS}/{PASS + FAIL} passed")
    if FAIL > 0:
        sys.exit(1)


if __name__ == "__main__":
    main()
