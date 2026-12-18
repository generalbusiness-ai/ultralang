#!/usr/bin/env python3
"""Differential test suite (>=40 tests) & 50,000-row analytical benchmarks for examples/ultrasql vs /usr/bin/sqlite3."""

import os
import subprocess
import sys
import tempfile
import time

SQLITE3 = "/usr/bin/sqlite3"


def run_cmd(cmd, stdin_data=None):
    t0 = time.perf_counter()
    p = subprocess.run(
        cmd,
        input=stdin_data,
        capture_output=True,
        timeout=60,
    )
    dt = time.perf_counter() - t0
    return p.stdout, p.stderr, p.returncode, dt


def run_ultra(bin_path, sql, db_path=":memory:", csv=False, use_stdin=False):
    cmd = [bin_path, db_path]
    if csv:
        cmd.append("--csv")
    if use_stdin:
        return run_cmd(cmd, stdin_data=sql.encode("utf-8"))
    cmd.extend(["-c", sql])
    return run_cmd(cmd)


def run_sqlite(sql, db_path=":memory:", csv=False, use_stdin=False):
    cmd = [SQLITE3]
    if csv:
        cmd.append("-csv")
    cmd.append(db_path)
    if use_stdin:
        return run_cmd(cmd, stdin_data=sql.encode("utf-8"))
    cmd.append(sql)
    return run_cmd(cmd)


def check_parity(bin_path, name, sql, csv=False, use_stdin=False):
    u_out, u_err, u_rc, _ = run_ultra(bin_path, sql, csv=csv, use_stdin=use_stdin)
    s_out, s_err, s_rc, _ = run_sqlite(sql, csv=csv, use_stdin=use_stdin)
    if u_rc != 0 or s_rc != 0:
        raise AssertionError(
            f"[{name}] non-zero rc: ultra={u_rc} (err={u_err!r}), sqlite={s_rc} (err={s_err!r})"
        )
    if u_out != s_out:
        raise AssertionError(
            f"[{name}] stdout mismatch!\n"
            f"  SQL:    {sql[:200]!r}\n"
            f"  ultra:  {u_out[:400]!r}\n"
            f"  sqlite: {s_out[:400]!r}"
        )


def run_differential_tests(bin_path):
    tests = [
        (
            "01_literals_and_null",
            "SELECT 0, 42, -9999999999, 'hello', '', 'it''s ''quoted''', NULL;",
        ),
        (
            "02_arithmetic_precedence",
            "SELECT 1 + 2 * 3, (1 + 2) * 3, 10 - 3 - 2, -5 + 8, -(2 + 3) * 4, "
            "7 / 2, -7 / 2, 7 % 2, -7 % 2, 7 / 0, 7 % 0, 1 + NULL;",
        ),
        (
            "03_create_insert_select_star",
            "create table Users (id INT PRIMARY KEY, name TEXT, age INTEGER);"
            "INSERT INTO users VALUES (1, 'Alice', 30), (2, 'Bob', 25), (3, 'Cara', 35);"
            "select * from USERS;",
        ),
        (
            "04_create_if_not_exists_and_drop",
            "CREATE TABLE t (a INT);"
            "CREATE TABLE IF NOT EXISTS t (a INT, b TEXT);"
            "INSERT INTO t VALUES (10), (20);"
            "SELECT * FROM t;"
            "DROP TABLE IF EXISTS no_such_table;"
            "DROP TABLE t;"
            "CREATE TABLE t (x TEXT);"
            "INSERT INTO t VALUES ('reborn');"
            "SELECT * FROM t;",
        ),
        (
            "05_partial_columns_and_nulls",
            "CREATE TABLE items (id INT, label TEXT, qty INT);"
            "INSERT INTO items (id, qty) VALUES (1, 10), (2, NULL);"
            "INSERT INTO items (label, id) VALUES ('bolt', 3);"
            "SELECT id, label, qty, label IS NULL, qty IS NOT NULL FROM items ORDER BY id;",
        ),
        (
            "06_insert_expressions_in_values",
            "CREATE TABLE calc (a INT, b INT, c TEXT);"
            "INSERT INTO calc VALUES (1 + 2 * 3, -(4 + 5), 'ok'), (100 / 4, 17 % 5, NULL);"
            "SELECT * FROM calc;",
        ),
        (
            "07_where_comparisons",
            "CREATE TABLE t (id INT, name TEXT, score INT);"
            "INSERT INTO t VALUES (1,'alpha',10),(2,'beta',20),(3,'gamma',20),(4,'delta',30);"
            "SELECT id FROM t WHERE score > 10 AND score <= 20 ORDER BY id;"
            "SELECT id FROM t WHERE score != 20 AND name <> 'alpha' ORDER BY id;"
            "SELECT id FROM t WHERE name >= 'beta' AND name < 'gamma' ORDER BY id;",
        ),
        (
            "08_three_valued_logic",
            "SELECT 1 AND 1, 1 AND 0, 1 AND NULL, 0 AND NULL, NULL AND NULL, "
            "1 OR 0, 0 OR 0, 1 OR NULL, 0 OR NULL, NULL OR NULL, "
            "NOT 0, NOT 1, NOT NULL, (1 = NULL), (NULL = NULL);",
        ),
        (
            "09_like_wildcards",
            "CREATE TABLE w (id INT, s TEXT);"
            "INSERT INTO w VALUES (1,'Apple'),(2,'apricot'),(3,'Banana'),(4,'a_b'),(5,'ab'),(6,NULL);"
            "SELECT id, s FROM w WHERE s LIKE 'a%' ORDER BY id;"
            "SELECT id, s FROM w WHERE s LIKE 'a_b' ORDER BY id;"
            "SELECT id, s FROM w WHERE s LIKE '%na%' ORDER BY id;"
            "SELECT id, s FROM w WHERE s NOT LIKE 'a%' ORDER BY id;",
        ),
        (
            "10_in_and_not_in",
            "CREATE TABLE t (id INT, tag TEXT);"
            "INSERT INTO t VALUES (1,'x'),(2,'y'),(3,'z'),(4,NULL);"
            "SELECT id FROM t WHERE id IN (1, 3, 99) ORDER BY id;"
            "SELECT id FROM t WHERE tag NOT IN ('x', 'z') ORDER BY id;"
            "SELECT 1 IN (1, NULL), 3 IN (1, NULL), 3 NOT IN (1, NULL), NULL IN (1, 2);",
        ),
        (
            "11_distinct_single_and_multi",
            "CREATE TABLE d (a INT, b TEXT);"
            "INSERT INTO d VALUES (1,'x'),(1,'x'),(1,'y'),(NULL,'x'),(NULL,'x'),(2,NULL),(2,NULL);"
            "SELECT DISTINCT a FROM d ORDER BY a;"
            "SELECT DISTINCT a, b FROM d ORDER BY a, b;",
        ),
        (
            "12_order_by_nulls_asc_desc",
            "CREATE TABLE n (x INT, s TEXT);"
            "INSERT INTO n VALUES (2,'b'),(NULL,NULL),(1,'a'),(3,'c'),(NULL,'z');"
            "SELECT x FROM n ORDER BY x ASC;"
            "SELECT x FROM n ORDER BY x DESC;"
            "SELECT s FROM n ORDER BY s ASC;"
            "SELECT s FROM n ORDER BY s DESC;",
        ),
        (
            "13_order_by_multi_key",
            "CREATE TABLE emp (id INT, dept TEXT, sal INT);"
            "INSERT INTO emp VALUES (1,'eng',120),(2,'eng',150),(3,'ops',150),(4,'eng',150),(5,'ops',90);"
            "SELECT id, dept, sal FROM emp ORDER BY dept ASC, sal DESC, id ASC;",
        ),
        (
            "14_order_by_unprojected_column",
            "CREATE TABLE p (id INT, name TEXT, rank INT);"
            "INSERT INTO p VALUES (1,'low',10),(2,'high',100),(3,'mid',50);"
            "SELECT name FROM p ORDER BY rank DESC, id ASC;",
        ),
        (
            "15_order_by_alias_and_expr",
            "CREATE TABLE r (id INT, a INT, b INT);"
            "INSERT INTO r VALUES (1,3,7),(2,10,5),(3,4,6);"
            "SELECT id, a + b AS tot FROM r ORDER BY tot DESC, id ASC;"
            "SELECT id, a * 2 FROM r ORDER BY 2 DESC, 1 ASC;",
        ),
        (
            "16_limit_and_offset",
            "CREATE TABLE seq (id INT);"
            "INSERT INTO seq VALUES (1),(2),(3),(4),(5),(6),(7),(8),(9),(10);"
            "SELECT id FROM seq LIMIT 3;"
            "SELECT id FROM seq LIMIT 3 OFFSET 4;"
            "SELECT id FROM seq ORDER BY id DESC LIMIT 4 OFFSET 2;"
            "SELECT id FROM seq LIMIT 0;"
            "SELECT id FROM seq LIMIT 5 OFFSET 50;",
        ),
        (
            "17_whole_table_aggregates",
            "CREATE TABLE m (v INT);"
            "INSERT INTO m VALUES (10),(NULL),(20),(30),(NULL),(40);"
            "SELECT COUNT(*), COUNT(v), SUM(v), MIN(v), MAX(v), AVG(v) FROM m;",
        ),
        (
            "18_whole_table_aggregates_empty",
            "CREATE TABLE m (v INT);"
            "SELECT COUNT(*), COUNT(v), SUM(v), MIN(v), MAX(v), AVG(v) FROM m;",
        ),
        (
            "19_avg_formatting_parity",
            "CREATE TABLE a (g INT, v INT);"
            "INSERT INTO a VALUES (1,2),(1,4),(2,0),(2,0),(3,-1),(3,-2),(4,1),(4,1),(4,2),(5,10),(5,20),(5,30),(5,40),(5,51);"
            "SELECT g, AVG(v) FROM a GROUP BY g ORDER BY g;",
        ),
        (
            "20_text_min_max_aggregates",
            "CREATE TABLE s (g INT, name TEXT);"
            "INSERT INTO s VALUES (1,'charlie'),(1,'alice'),(1,NULL),(1,'bob'),(2,'zebra'),(2,'ant');"
            "SELECT MIN(name), MAX(name) FROM s;"
            "SELECT g, MIN(name), MAX(name), COUNT(name) FROM s GROUP BY g ORDER BY g;",
        ),
        (
            "21_group_by_single_int",
            "CREATE TABLE sales (cat INT, amt INT);"
            "INSERT INTO sales VALUES (1,10),(2,50),(1,20),(3,5),(2,30),(1,NULL),(2,20);"
            "SELECT cat, COUNT(*), COUNT(amt), SUM(amt), MIN(amt), MAX(amt) FROM sales GROUP BY cat ORDER BY cat;",
        ),
        (
            "22_group_by_text_with_null",
            "CREATE TABLE t (k TEXT, v INT);"
            "INSERT INTO t VALUES (NULL,1),(NULL,2),('a',3),('b',4),('a',7);"
            "SELECT k, COUNT(*), COUNT(k), SUM(v) FROM t GROUP BY k ORDER BY k;",
        ),
        (
            "23_group_by_multi_column",
            "CREATE TABLE g (reg TEXT, cat INT, v INT);"
            "INSERT INTO g VALUES ('us',1,10),('us',2,20),('eu',1,5),('us',1,15),('eu',1,25),('eu',2,7);"
            "SELECT reg, cat, COUNT(*), SUM(v) FROM g GROUP BY reg, cat ORDER BY reg ASC, cat ASC;",
        ),
        (
            "24_group_by_having_agg",
            "CREATE TABLE t (k TEXT, v INT);"
            "INSERT INTO t VALUES ('a',10),('a',20),('b',5),('c',100),('c',200),('d',1),('d',2);"
            "SELECT k, COUNT(*), SUM(v) FROM t GROUP BY k HAVING COUNT(*) >= 2 AND SUM(v) > 10 ORDER BY k;",
        ),
        (
            "25_group_by_having_alias",
            "CREATE TABLE t (k TEXT, v INT);"
            "INSERT INTO t VALUES ('a',1),('a',5),('b',2),('c',9),('c',1);"
            "SELECT k, SUM(v) AS total FROM t GROUP BY k HAVING total >= 6 ORDER BY total DESC, k ASC;",
        ),
        (
            "26_group_by_empty_table",
            "CREATE TABLE t (k TEXT, v INT);"
            "SELECT k, COUNT(*), SUM(v) FROM t GROUP BY k;",
        ),
        (
            "27_inner_join_one_to_one",
            "CREATE TABLE u (id INT PRIMARY KEY, name TEXT);"
            "CREATE TABLE p (uid INT, city TEXT);"
            "INSERT INTO u VALUES (1,'Alice'),(2,'Bob'),(3,'Cara');"
            "INSERT INTO p VALUES (2,'NYC'),(1,'SF'),(4,'LA');"
            "SELECT u.id, u.name, p.city FROM u INNER JOIN p ON u.id = p.uid ORDER BY u.id;",
        ),
        (
            "28_inner_join_one_to_many",
            "CREATE TABLE dept (id INT, dname TEXT);"
            "CREATE TABLE emp (id INT, did INT, ename TEXT, sal INT);"
            "INSERT INTO dept VALUES (10,'Eng'),(20,'Sales'),(30,'Empty');"
            "INSERT INTO emp VALUES (1,10,'A',100),(2,10,'B',120),(3,20,'C',90),(4,10,'D',110),(5,99,'X',50);"
            "SELECT d.dname, e.ename, e.sal FROM dept d INNER JOIN emp e ON d.id = e.did "
            "WHERE e.sal >= 100 ORDER BY d.dname, e.id;",
        ),
        (
            "29_inner_join_text_keys_and_nulls",
            "CREATE TABLE a (code TEXT, v INT);"
            "CREATE TABLE b (code TEXT, label TEXT);"
            "INSERT INTO a VALUES ('k1',10),(NULL,20),('k2',30),('k1',40);"
            "INSERT INTO b VALUES ('k1','one'),('k2','two'),(NULL,'null_should_not_join');"
            "SELECT a.code, a.v, b.label FROM a INNER JOIN b ON a.code = b.code ORDER BY a.code, a.v;",
        ),
        (
            "30_inner_join_three_tables_group_by",
            "CREATE TABLE cats (id INT, cname TEXT);"
            "CREATE TABLE prods (id INT, cid INT, pname TEXT, price INT);"
            "CREATE TABLE orders (id INT, pid INT, qty INT);"
            "INSERT INTO cats VALUES (1,'Books'),(2,'Games');"
            "INSERT INTO prods VALUES (10,1,'SQL',30),(11,1,'Rust',40),(12,2,'Chess',20);"
            "INSERT INTO orders VALUES (1,10,2),(2,11,1),(3,12,5),(4,10,3);"
            "SELECT c.cname, COUNT(*), SUM(o.qty * p.price) AS rev "
            "FROM orders o INNER JOIN prods p ON o.pid = p.id INNER JOIN cats c ON p.cid = c.id "
            "GROUP BY c.cname ORDER BY rev DESC;",
        ),
        (
            "31_join_select_star_and_qualified_star",
            "CREATE TABLE a (id INT, x TEXT);"
            "CREATE TABLE b (id INT, y INT);"
            "INSERT INTO a VALUES (1,'hi'),(2,'lo');"
            "INSERT INTO b VALUES (2,200),(1,100);"
            "SELECT * FROM a INNER JOIN b ON a.id = b.id ORDER BY a.id;"
            "SELECT a.*, b.y FROM a INNER JOIN b ON a.id = b.id ORDER BY b.y DESC;",
        ),
        (
            "32_update_where_and_simultaneous_set",
            "CREATE TABLE t (id INT, a INT, b INT, note TEXT);"
            "INSERT INTO t VALUES (1,10,20,'init'),(2,30,40,'init'),(3,50,60,'keep');"
            "UPDATE t SET a = b, b = a, note = 'swapped' WHERE id <= 2;"
            "UPDATE t SET a = a + 100 WHERE id = 2;"
            "SELECT * FROM t ORDER BY id;",
        ),
        (
            "33_delete_where_and_post_delete_ops",
            "CREATE TABLE t (id INT, grp INT, v INT);"
            "INSERT INTO t VALUES (1,1,10),(2,1,20),(3,2,30),(4,2,40),(5,1,50);"
            "DELETE FROM t WHERE id = 2 OR id = 4;"
            "INSERT INTO t VALUES (6,2,60);"
            "UPDATE t SET v = v + 1 WHERE grp = 1;"
            "SELECT id, grp, v FROM t ORDER BY id;"
            "SELECT grp, COUNT(*), SUM(v) FROM t GROUP BY grp ORDER BY grp;",
        ),
        (
            "34_tx_begin_commit",
            "CREATE TABLE acc (id INT, bal INT);"
            "INSERT INTO acc VALUES (1, 100), (2, 200);"
            "BEGIN TRANSACTION;"
            "UPDATE acc SET bal = bal - 50 WHERE id = 1;"
            "UPDATE acc SET bal = bal + 50 WHERE id = 2;"
            "INSERT INTO acc VALUES (3, 300);"
            "COMMIT;"
            "SELECT * FROM acc ORDER BY id;",
        ),
        (
            "35_tx_rollback_dml_exact",
            "CREATE TABLE acc (id INT, name TEXT, bal INT);"
            "INSERT INTO acc VALUES (1,'alice',100),(2,'bob',200),(3,'cara',300);"
            "BEGIN;"
            "INSERT INTO acc VALUES (4,'dave',400),(5,'eve',500);"
            "UPDATE acc SET bal = 999, name = 'hacked' WHERE id = 1;"
            "DELETE FROM acc WHERE id = 2;"
            "UPDATE acc SET bal = 0 WHERE id = 4;"
            "ROLLBACK;"
            "SELECT * FROM acc ORDER BY id;",
        ),
        (
            "36_tx_rollback_ddl",
            "CREATE TABLE orig (id INT, v TEXT);"
            "INSERT INTO orig VALUES (1,'safe'),(2,'sound');"
            "BEGIN;"
            "CREATE TABLE temp_t (x INT);"
            "INSERT INTO temp_t VALUES (42);"
            "DROP TABLE orig;"
            "CREATE TABLE orig (id INT, v TEXT);"
            "INSERT INTO orig VALUES (99,'fake');"
            "ROLLBACK;"
            "SELECT * FROM orig ORDER BY id;",
        ),
    ]

    passed = 0
    for name, sql in tests:
        check_parity(bin_path, name, sql)
        passed += 1

    # 37. CSV output mode (--csv and --mode csv) parity with sqlite3 -csv
    csv_sql = (
        "CREATE TABLE c (id INT, txt TEXT, val INT);"
        "INSERT INTO c VALUES (1,'plain',10),(2,'has,comma',NULL),(3,'has\"quote',30),(4,'both,\"here',40);"
        "SELECT * FROM c ORDER BY id;"
    )
    check_parity(bin_path, "37_csv_mode_flag", csv_sql, csv=True)
    # Also verify --mode csv flag explicitly
    u_out, u_err, u_rc, _ = run_cmd([bin_path, ":memory:", "--mode", "csv", "-c", csv_sql])
    s_out, _, s_rc, _ = run_sqlite(csv_sql, csv=True)
    assert u_rc == 0 and s_rc == 0 and u_out == s_out, f"37_mode_csv mismatch: {u_out!r} vs {s_out!r}"
    passed += 1

    # 38. Comments (-- and /* */) & stdin multiline execution
    stdin_sql = """
    -- Create a table with comments
    CREATE TABLE notes (id INT, body TEXT);
    /* Multi-line
       block comment */
    INSERT INTO notes VALUES
      (1, 'first -- not a comment'),
      (2, 'second'); -- trailing comment
    SELECT id, body FROM notes ORDER BY id;
    """
    check_parity(bin_path, "38_comments_and_stdin", stdin_sql, use_stdin=True)
    passed += 1

    # 39. WAL persistence across process restarts (COMMIT survives, ROLLBACK does NOT!)
    with tempfile.TemporaryDirectory() as td:
        u_db = os.path.join(td, "test.ultrasql")
        s_db = os.path.join(td, "test.sqlite")

        step1 = (
            "CREATE TABLE kv (k TEXT, v INT);"
            "INSERT INTO kv VALUES ('a', 1), ('b', 2);"
            "BEGIN;"
            "INSERT INTO kv VALUES ('c', 3);"
            "UPDATE kv SET v = 10 WHERE k = 'a';"
            "COMMIT;"
            "BEGIN;"
            "INSERT INTO kv VALUES ('ghost', 999);"
            "DELETE FROM kv WHERE k = 'b';"
            "UPDATE kv SET v = -1 WHERE k = 'a';"
            "ROLLBACK;"
        )
        step2 = (
            "SELECT k, v FROM kv ORDER BY k;"
            "BEGIN;"
            "DELETE FROM kv WHERE k = 'b';"
            "INSERT INTO kv VALUES ('d', 4);"
            "COMMIT;"
        )
        step3 = "SELECT k, v FROM kv ORDER BY k;"

        for idx, step in enumerate([step1, step2, step3], 1):
            uo, ue, urc, _ = run_ultra(bin_path, step, db_path=u_db)
            so, se, src, _ = run_sqlite(step, db_path=s_db)
            assert urc == 0 and src == 0, f"WAL step {idx} failed: u={ue!r} s={se!r}"
            assert uo == so, f"WAL step {idx} mismatch: u={uo!r} s={so!r}"
    passed += 1

    # 40. Error handling: invalid SQL, missing table, missing col, dup table, tx misuse
    err_cases = [
        ("invalid_syntax", "SELEC 1;"),
        ("missing_table", "SELECT * FROM does_not_exist;"),
        ("missing_col", "CREATE TABLE t (a INT); SELECT nope FROM t;"),
        ("dup_table", "CREATE TABLE t (a INT); CREATE TABLE t (b INT);"),
        ("drop_missing", "DROP TABLE missing_tbl;"),
        ("commit_no_tx", "COMMIT;"),
        ("rollback_no_tx", "ROLLBACK;"),
        ("nested_begin", "BEGIN; BEGIN;"),
    ]
    for ename, esql in err_cases:
        _, ue, urc, _ = run_ultra(bin_path, esql)
        assert urc != 0 and len(ue) > 0, f"error case {ename} should fail (rc={urc}, err={ue!r})"
    passed += 1

    print(f"Differential tests: {passed}/{passed} PASSED (100% byte-for-byte parity vs sqlite3!)")


def build_50k_inserts():
    lines = [
        "BEGIN;",
        "CREATE TABLE orders (id INT PRIMARY KEY, prod_id INT, cat TEXT, amount INT);",
    ]
    cats = ["books", "electronics", "clothing", "home", "sports", "toys", "food", "music", "garden", "tools"]
    # Batch 50 rows per multi-row INSERT (1,000 INSERTs = 50,000 rows, valid in both sqlite3 and ultrasql!)
    for base in range(0, 50000, 50):
        vals = []
        for i in range(base + 1, base + 51):
            pid = (i * 37) % 500 + 1
            cat = cats[i % 10]
            amt = (i * 7919 + 13) % 10000 + 1
            vals.append(f"({i},{pid},'{cat}',{amt})")
        lines.append("INSERT INTO orders VALUES " + ",".join(vals) + ";")
    lines.append("COMMIT;")
    return "\n".join(lines) + "\n"


def build_products_500():
    lines = [
        "BEGIN;",
        "CREATE TABLE products (id INT PRIMARY KEY, pcat TEXT, unit_cost INT);",
    ]
    pcats = ["tier_a", "tier_b", "tier_c", "tier_d", "tier_e"]
    vals = []
    for pid in range(1, 501):
        pcat = pcats[pid % 5]
        cost = (pid * 17) % 200 + 10
        vals.append(f"({pid},'{pcat}',{cost})")
    lines.append("INSERT INTO products VALUES " + ",".join(vals) + ";")
    lines.append("COMMIT;")
    return "\n".join(lines) + "\n"


def run_benchmarks(bin_path):
    orders_sql = build_50k_inserts()
    prods_sql = build_products_500()

    benchmarks = [
        (
            "bulk_insert_50k",
            orders_sql + "SELECT COUNT(*) FROM orders;\n",
        ),
        (
            "filter_scan_50k",
            orders_sql
            + "SELECT COUNT(*), SUM(amount) FROM orders WHERE amount >= 2500 AND amount <= 7500 AND prod_id <= 250;\n",
        ),
        (
            "group_by_50k",
            orders_sql
            + "SELECT cat, COUNT(*), SUM(amount), MIN(amount), MAX(amount) FROM orders GROUP BY cat ORDER BY cat ASC;\n",
        ),
        (
            "hash_join_50k",
            orders_sql
            + prods_sql
            + "SELECT p.pcat, COUNT(*), SUM(o.amount), SUM(p.unit_cost) "
            "FROM orders o INNER JOIN products p ON o.prod_id = p.id "
            "GROUP BY p.pcat ORDER BY p.pcat ASC;\n",
        ),
        (
            "order_limit_50k",
            orders_sql
            + "SELECT id, prod_id, cat, amount FROM orders ORDER BY amount DESC, id ASC LIMIT 20;\n",
        ),
    ]

    print("\n=== 50,000-Row Analytical SQL Benchmarks (ultrasql vs /usr/bin/sqlite3) ===")
    print(f"{'Benchmark':<20} {'ultrasql (ms)':>14} {'sqlite3 (ms)':>14} {'Speedup':>10} {'Parity':>8}")
    print("-" * 70)

    # Warmup binary in OS cache
    run_ultra(bin_path, "SELECT 1;")
    run_sqlite("SELECT 1;")

    for name, sql in benchmarks:
        # Best of 3 runs for each engine
        u_best = 1e9
        s_best = 1e9
        u_out_ref = None
        s_out_ref = None
        for _ in range(3):
            uo, ue, urc, udt = run_ultra(bin_path, sql, use_stdin=True)
            assert urc == 0, f"[{name}] ultrasql failed: {ue!r}"
            if u_out_ref is None:
                u_out_ref = uo
            if udt < u_best:
                u_best = udt

            so, se, src, sdt = run_sqlite(sql, use_stdin=True)
            assert src == 0, f"[{name}] sqlite3 failed: {se!r}"
            if s_out_ref is None:
                s_out_ref = so
            if sdt < s_best:
                s_best = sdt

        assert u_out_ref == s_out_ref, (
            f"[{name}] BENCHMARK PARITY MISMATCH!\n"
            f"  ultra:  {u_out_ref!r}\n"
            f"  sqlite: {s_out_ref!r}"
        )
        speedup = s_best / u_best if u_best > 0 else 0.0
        print(f"{name:<20} {u_best*1000:>13.2f} {s_best*1000:>13.2f} {speedup:>9.2f}x {'EXACT':>8}")


def main():
    if len(sys.argv) < 2:
        print(f"Usage: {sys.argv[0]} <path-to-ultrasql-binary>", file=sys.stderr)
        sys.exit(2)
    bin_path = sys.argv[1]
    run_differential_tests(bin_path)
    run_benchmarks(bin_path)


if __name__ == "__main__":
    main()
