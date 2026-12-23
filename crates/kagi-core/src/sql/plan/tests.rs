use super::*;
use crate::Column;

fn answer(cells: Vec<Value>) -> ResultSet {
    ResultSet {
        columns: cells
            .iter()
            .enumerate()
            .map(|(n, _)| Column {
                name: format!("c{n}"),
                data_type: None,
            })
            .collect(),
        rows: vec![cells],
        ..ResultSet::default()
    }
}

fn json_answer(text: &str) -> ResultSet {
    answer(vec![Value::Text(text.into())])
}

fn outline(steps: &[PlanStep]) -> Vec<String> {
    fn walk(steps: &[PlanStep], depth: usize, out: &mut Vec<String>) {
        for step in steps {
            out.push(format!("{}{}", "  ".repeat(depth), step.label));
            walk(&step.children, depth + 1, out);
        }
    }
    let mut out = Vec::new();
    walk(steps, 0, &mut out);
    out
}

#[test]
fn each_engine_asks_its_own_way() {
    let sql = |dialect, text| explain_sql(dialect, text).unwrap();
    assert_eq!(
        sql(Dialect::Postgres, "  SELECT 1;\n"),
        "EXPLAIN (FORMAT JSON) SELECT 1"
    );
    assert_eq!(
        sql(Dialect::Duckdb, "SELECT 1"),
        "EXPLAIN (FORMAT JSON) SELECT 1"
    );
    assert_eq!(
        sql(Dialect::Mysql, "SELECT 1;;"),
        "EXPLAIN FORMAT=JSON SELECT 1"
    );
    assert_eq!(
        sql(Dialect::Sqlite, "SELECT 1"),
        "EXPLAIN QUERY PLAN SELECT 1"
    );
}

#[test]
fn only_one_statement_is_explained() {
    let sql = |text| explain_sql(Dialect::Postgres, text);
    for (text, statement) in [
        ("SELECT 1; -- done\n/* really */ ;", "SELECT 1"),
        ("SELECT ';' AS x", "SELECT ';' AS x"),
        ("SELECT 'it''s; fine'", "SELECT 'it''s; fine'"),
        ("SELECT \"a;b\" FROM t", "SELECT \"a;b\" FROM t"),
        (
            "SELECT 1 -- a ; in a comment\n",
            "SELECT 1 -- a ; in a comment",
        ),
        ("SELECT /* ; */ 1", "SELECT /* ; */ 1"),
        (
            "SELECT $$a;b$$, $tag$c;d$tag$",
            "SELECT $$a;b$$, $tag$c;d$tag$",
        ),
        ("SELECT $1; ", "SELECT $1"),
        ("SELECT caf\u{e9}; -- \u{e9}", "SELECT caf\u{e9}"),
    ] {
        assert_eq!(
            sql(text).unwrap(),
            format!("EXPLAIN (FORMAT JSON) {statement}"),
            "{text}"
        );
    }
    for text in [
        "SELECT 1; DELETE FROM t",
        "SELECT 1;\nDROP TABLE t; -- gone",
        "SELECT 'x'; SELECT ';'",
    ] {
        let error = sql(text).unwrap_err();
        assert!(error.to_string().contains("one statement"), "{text}");
    }
}

#[test]
fn a_postgres_plan_has_costs_rows_and_conditions() {
    let plan = read_plan(
        Dialect::Postgres,
        &json_answer(include_str!("fixtures/postgres.json")),
    )
    .unwrap();
    assert_eq!(
        outline(&plan),
        [
            "Sort",
            "  Aggregate",
            "    Hash Join",
            "      Seq Scan on o",
            "      Hash",
            "        Bitmap Heap Scan on u",
            "          Bitmap Index Scan using u_city",
        ]
    );
    let sort = &plan[0];
    assert_eq!(sort.cost, Some(104.88));
    assert_eq!(sort.rows, Some(1));
    assert_eq!(sort.detail.as_deref(), Some("Sort Key: (count(*)) DESC"));
    let join = &sort.children[0].children[0];
    assert_eq!(
        join.detail.as_deref(),
        Some("Join Type: Inner \u{b7} Hash Cond: (o.u = u.id)")
    );
    assert_eq!(join.children[0].rows, Some(5000));
    assert_eq!(join.time, None, "not run");
}

#[test]
fn an_analyzed_postgres_plan_has_times_over_its_loops() {
    let plan = read_plan(
        Dialect::Postgres,
        &json_answer(
            r#"[{"Plan": {"Node Type": "Index Scan", "Relation Name": "users", "Alias": "u",
                "Index Name": "users_pkey", "Total Cost": 8.3, "Plan Rows": 1,
                "Actual Rows": 2, "Actual Loops": 3, "Actual Total Time": 0.5}}]"#,
        ),
    )
    .unwrap();
    assert_eq!(plan[0].label, "Index Scan on users u using users_pkey");
    assert_eq!(plan[0].rows, Some(6));
    assert_eq!(plan[0].time, Some(1.5));
}

#[test]
fn a_mysql_plan_nests_its_operations_and_tables() {
    let plan = read_plan(
        Dialect::Mysql,
        &json_answer(include_str!("fixtures/mysql.json")),
    )
    .unwrap();
    assert_eq!(
        outline(&plan),
        [
            "Query block #1",
            "  Sort",
            "    Group",
            "      Nested loop",
            "        Lookup on u",
            "        Lookup on o",
        ]
    );
    assert_eq!(plan[0].cost, Some(1.15));
    let tables = &plan[0].children[0].children[0].children[0];
    assert_eq!(tables.cost, Some(1.15), "the last table's prefix cost");
    assert_eq!(tables.children[0].rows, Some(2));
    assert_eq!(
        tables.children[0].detail.as_deref(),
        Some("key: u_city \u{b7} index only")
    );
}

#[test]
fn a_singlestore_plan_is_its_executors() {
    assert_eq!(
        explain_sql(Planner::Singlestore, "SELECT 1;").unwrap(),
        "EXPLAIN JSON SELECT 1"
    );
    let plan = read_plan(
        Planner::Singlestore,
        &json_answer(include_str!("fixtures/singlestore.json")),
    )
    .unwrap();
    let outline = outline(&plan);
    assert_eq!(outline[0], "Project");
    assert_eq!(outline[1], "  Top sort");
    assert!(
        outline.contains(&format!("{}Column store scan on probe.o", "  ".repeat(11))),
        "{outline:#?}"
    );
    assert_eq!(plan[0].rows, Some(1));
    let sort = &plan[0].children[0];
    assert_eq!(
        sort.detail.as_deref(),
        Some("order by: SUBQ_VWW_1.id \u{b7} limit: 5")
    );
    let join = &sort.children[0].children[0].children[0].children[0].children[0].children[0];
    assert_eq!(join.label, "Hash join");
    assert_eq!(join.rows, Some(3));
}

#[test]
fn a_mariadb_plan_has_its_own_spellings() {
    let plan = read_plan(
        Dialect::Mysql,
        &json_answer(include_str!("fixtures/mariadb.json")),
    )
    .unwrap();
    assert_eq!(
        outline(&plan),
        [
            "Query block #1",
            "  Sort",
            "    Temporary table",
            "      Index scan on u",
        ]
    );
    assert_eq!(plan[0].children[0].detail.as_deref(), Some("count(0) desc"));
    let table = &plan[0].children[0].children[0].children[0];
    assert_eq!((table.rows, table.cost), (Some(3), Some(0.002_820_78)));
    assert_eq!(
        table.detail.as_deref(),
        Some("key: u_city \u{b7} where: u.`id` > 1 \u{b7} index only")
    );
    let union = read_plan(
        Dialect::Mysql,
        &json_answer(
            r#"{"query_block": {"union_result": {"table_name": "<union1,2>", "access_type": "ALL",
                "query_specifications": [
                    {"dependent": false, "query_block": {"select_id": 1, "message": "No tables used"}},
                    {"dependent": false, "query_block": {"select_id": 2, "table": {"table_name": "t", "access_type": "ALL", "rows": 4}}}
                ]}}}"#,
        ),
    )
    .unwrap();
    assert_eq!(
        outline(&union),
        [
            "Query block",
            "  Union",
            "    Query block #1",
            "    Query block #2",
            "      Full scan on t",
        ]
    );
    assert_eq!(
        union[0].children[0].children[0].detail.as_deref(),
        Some("No tables used")
    );
}

#[test]
fn a_duckdb_plan_has_operators_and_estimated_rows() {
    let plan = read_plan(
        Dialect::Duckdb,
        &answer(vec![
            Value::Text("physical_plan".into()),
            Value::Text(
                r#"[{"name": "HASH_JOIN", "extra_info": {"Join Type": "INNER", "Conditions": "u = id",
                    "Estimated Cardinality": "438"}, "children": [
                    {"name": "SEQ_SCAN ", "children": [], "extra_info": {"Table": "shop.main.o",
                        "Type": "Sequential Scan", "Projections": ["u", "id"], "Estimated Cardinality": "5000"}}
                ]}]"#
                    .into(),
            ),
        ]),
    )
    .unwrap();
    assert_eq!(outline(&plan), ["Hash join", "  Seq scan on shop.main.o"]);
    assert_eq!(plan[0].rows, Some(438));
    assert_eq!(
        plan[0].detail.as_deref(),
        Some("Join Type: INNER \u{b7} Conditions: u = id")
    );
    assert_eq!(
        plan[0].children[0].detail.as_deref(),
        Some("Projections: u, id")
    );
    assert_eq!(plan[0].cost, None);
}

#[test]
fn a_sqlite_plan_is_a_tree_of_its_rows() {
    let row = |id: i64, parent: i64, detail: &str| {
        vec![
            Value::Int(id),
            Value::Int(parent),
            Value::Int(0),
            Value::Text(detail.into()),
        ]
    };
    let result = ResultSet {
        rows: vec![
            row(3, 0, "SCAN o"),
            row(5, 0, "SEARCH u USING INTEGER PRIMARY KEY (rowid=?)"),
            row(8, 0, "USE TEMP B-TREE FOR ORDER BY"),
            row(9, 8, "nested"),
        ],
        ..ResultSet::default()
    };
    assert_eq!(
        outline(&read_plan(Dialect::Sqlite, &result).unwrap()),
        [
            "SCAN o",
            "SEARCH u USING INTEGER PRIMARY KEY (rowid=?)",
            "USE TEMP B-TREE FOR ORDER BY",
            "  nested",
        ]
    );
    let looped = ResultSet {
        rows: vec![row(1, 0, "a"), row(2, 2, "b")],
        ..ResultSet::default()
    };
    assert_eq!(
        outline(&read_plan(Dialect::Sqlite, &looped).unwrap()),
        ["a"]
    );
    let repeated = ResultSet {
        rows: (0..20).map(|_| row(1, 0, "x")).collect(),
        ..ResultSet::default()
    };
    assert_eq!(read_plan(Dialect::Sqlite, &repeated).unwrap().len(), 20);
}

#[test]
fn answers_that_are_no_plan_say_so() {
    for (dialect, result) in [
        (Dialect::Postgres, ResultSet::default()),
        (Dialect::Postgres, json_answer("not json")),
        (Dialect::Postgres, json_answer("[]")),
        (Dialect::Mysql, json_answer("{}")),
        (Dialect::Duckdb, json_answer("[{}]")),
        (Dialect::Sqlite, json_answer("SCAN t")),
        (Dialect::Sqlserver, json_answer("not xml")),
        (Dialect::Sqlserver, json_answer("<other/>")),
        (Dialect::Sqlserver, json_answer("<ShowPlanXML/>")),
    ] {
        let error = read_plan(dialect, &result).unwrap_err();
        assert!(error.to_string().contains("plan"), "{dialect:?}: {error}");
    }
    assert_eq!(number(Some(&serde_json::json!("1.5"))), Some(1.5));
    assert_eq!(number(Some(&serde_json::json!("inf"))), None);
    assert_eq!(count(Some(&serde_json::json!(2.6))), Some(3));
    assert_eq!(count(Some(&serde_json::json!(-1.0))), None);
}

#[test]
fn doris_s_shape_plan_reads_into_steps() {
    assert_eq!(
        explain_sql(Planner::Doris, "SELECT 1").unwrap(),
        "EXPLAIN SHAPE PLAN SELECT 1"
    );
    let lines = [
        "PhysicalResultSink",
        "--PhysicalTopN[MERGE_SORT]",
        "----hashAgg[GLOBAL]",
        "------hashJoin[INNER_JOIN broadcast] hashCondition=((d.k = t.id)) otherCondition=()",
        "--------filter((t.__DORIS_DELETE_SIGN__ = 0) and (t.amount > 1.00))",
        "----------PhysicalOlapScan[t]",
        "--------PhysicalOlapScan[d]",
    ];
    let result = ResultSet {
        columns: vec![Column {
            name: "Explain String(Nereids Planner)".into(),
            data_type: None,
        }],
        rows: lines
            .iter()
            .map(|l| vec![Value::Text((*l).into())])
            .collect(),
        ..ResultSet::default()
    };
    let plan = read_plan(Planner::Doris, &result).unwrap();
    assert_eq!(
        outline(&plan),
        [
            "PhysicalResultSink",
            "  PhysicalTopN",
            "    hashAgg",
            "      hashJoin",
            "        filter",
            "          PhysicalOlapScan",
            "        PhysicalOlapScan",
        ]
    );
    let join = &plan[0].children[0].children[0].children[0];
    assert_eq!(
        join.detail.as_deref(),
        Some("INNER_JOIN broadcast \u{b7} hashCondition=((d.k = t.id))"),
        "an empty condition says nothing"
    );
    assert_eq!(
        join.children[0].detail.as_deref(),
        Some("(t.__DORIS_DELETE_SIGN__ = 0) and (t.amount > 1.00)")
    );
    assert_eq!(join.children[0].children[0].detail.as_deref(), Some("t"));
}

#[test]
fn cratedb_s_text_tree_reads_into_steps() {
    assert_eq!(
        explain_sql(Planner::Crate, "SELECT 1;").unwrap(),
        "EXPLAIN SELECT 1"
    );
    let tree = "Limit[5::bigint;0] (rows=unknown)\n  \u{2514} OrderBy[count(*) DESC] (rows=unknown)\n    \u{2514} GroupHashAggregate[name | count(*)] (rows=3)\n      \u{2514} HashJoin[INNER | (id = id)] (rows=unknown)\n        \u{251c} Collect[kp.t | [name, id] | (amount > 1.0)] (rows=12)\n        \u{2514} Rename[id] AS u (rows=unknown)\n          \u{2514} Collect[kp.users | [id] | true] (rows=unknown)";
    let result = ResultSet {
        columns: vec![Column {
            name: "QUERY PLAN".into(),
            data_type: None,
        }],
        rows: vec![vec![Value::Text(tree.into())]],
        ..ResultSet::default()
    };
    let plan = read_plan(Planner::Crate, &result).unwrap();
    assert_eq!(
        outline(&plan),
        [
            "Limit",
            "  OrderBy",
            "    GroupHashAggregate",
            "      HashJoin",
            "        Collect",
            "        Rename AS u",
            "          Collect",
        ]
    );
    let join = &plan[0].children[0].children[0].children[0];
    assert_eq!(plan[0].rows, None, "unknown");
    assert_eq!(plan[0].children[0].children[0].rows, Some(3));
    assert_eq!(join.detail.as_deref(), Some("INNER \u{b7} (id = id)"));
    assert_eq!(
        join.children[0].detail.as_deref(),
        Some("kp.t \u{b7} [name, id] \u{b7} (amount > 1.0)"),
        "the column list's commas stay in its part"
    );
    assert_eq!(join.children[0].rows, Some(12));

    let costless = ResultSet {
        rows: vec![vec![Value::Text(
            "Get[kp.t | id | DocKeys{1} | (id = 1)]".into(),
        )]],
        ..result
    };
    let plan = read_plan(Planner::Crate, &costless).unwrap();
    assert_eq!(outline(&plan), ["Get"]);
    assert_eq!(plan[0].rows, None);
}

#[test]
fn cockroach_s_text_tree_reads_into_steps() {
    assert_eq!(
        explain_sql(Planner::Cockroach, "SELECT 1;").unwrap(),
        "EXPLAIN SELECT 1"
    );
    let lines = [
        "distribution: local",
        "vectorized: true",
        "",
        "\u{2022} lookup join",
        "\u{2502} estimated row count: 1,200",
        "\u{2502} table: customers@customers_pkey",
        "\u{2502} equality: (customer_id) = (id)",
        "\u{2502} pred: city = 'Jakarta'",
        "\u{2502}",
        "\u{251c}\u{2500}\u{2500} \u{2022} filter",
        "\u{2502}   \u{2502} filter: quantity > 1",
        "\u{2502}   \u{2502}",
        "\u{2502}   \u{2514}\u{2500}\u{2500} \u{2022} scan",
        "\u{2502}         estimated row count: 5 (100% of the table; stats collected 22 minutes ago)",
        "\u{2502}         table: orders@orders_pkey",
        "\u{2502}",
        "\u{2514}\u{2500}\u{2500} \u{2022} scan",
        "      table: products@products_pkey",
        "",
        "index recommendations: 1",
        "1. type: index creation",
        "   SQL command: CREATE INDEX ON shop.public.customers (city);",
    ];
    let result = ResultSet {
        columns: vec![Column {
            name: "info".into(),
            data_type: None,
        }],
        rows: lines
            .iter()
            .map(|l| vec![Value::Text((*l).into())])
            .collect(),
        ..ResultSet::default()
    };
    let plan = read_plan(Planner::Cockroach, &result).unwrap();
    assert_eq!(
        outline(&plan),
        [
            "lookup join on customers@customers_pkey",
            "  filter",
            "    scan on orders@orders_pkey",
            "  scan on products@products_pkey",
        ]
    );
    assert_eq!(plan[0].rows, Some(1200));
    assert_eq!(
        plan[0].detail.as_deref(),
        Some("equality: (customer_id) = (id) \u{b7} pred: city = 'Jakarta'")
    );
    assert_eq!(plan[0].children[0].children[0].rows, Some(5));
    assert!(read_plan(Planner::Cockroach, &ResultSet::default()).is_err());
}

#[test]
fn sqlserver_asks_through_its_setting_and_its_driver_finds_the_statement() {
    let text = explain_sql(Dialect::Sqlserver, "SELECT 1;").unwrap();
    assert_eq!(text, "SET SHOWPLAN_XML ON;\nSELECT 1");
    assert_eq!(showplan_statement(&text), Some("SELECT 1"));
    assert_eq!(
        showplan_statement("  set showplan_xml on\nDELETE FROM t"),
        Some("DELETE FROM t")
    );
    assert_eq!(showplan_statement("SET SHOWPLAN_XML ON;"), None);
    assert_eq!(showplan_statement("SET SHOWPLAN_XML OFF; SELECT 1"), None);
    assert_eq!(showplan_statement("SELECT 1"), None);
    assert_eq!(showplan_statement("SET"), None);
    assert_eq!(
        showplan_statement("SET SHOWPLAN_XML ON; SELECT 1; SELECT 2"),
        None
    );
    assert_eq!(
        showplan_statement("SET SHOWPLAN_XML ON; set showplan_xml off"),
        None
    );
    assert_eq!(
        showplan_statement("SET SHOWPLAN_XML ON; SELECT ';' -- a\n"),
        Some("SELECT ';' -- a")
    );
}

#[test]
fn a_sqlserver_plan_has_operators_on_their_tables_with_seeks_and_filters() {
    let plan = read_plan(
        Dialect::Sqlserver,
        &json_answer(include_str!("fixtures/sqlserver.xml")),
    )
    .unwrap();
    assert_eq!(
        outline(&plan),
        [
            "Nested Loops",
            "  Clustered Index Seek on users u using PK__users__3213E83F9709B519",
            "  Sort",
            "    Clustered Index Scan on orders o using PK__orders__3213E83FB8FB2B64",
        ]
    );
    let join = &plan[0];
    assert_eq!(join.cost, Some(0.017_940_9), "its subtree's");
    assert_eq!(join.rows, Some(2), "1.63 rounded");
    assert_eq!(join.detail.as_deref(), Some("Inner Join"));
    assert_eq!(join.time, None, "not run");
    let [seek, sort] = &join.children[..] else {
        panic!("two inputs");
    };
    assert_eq!(seek.detail.as_deref(), Some("Seek: id = (1)"));
    assert_eq!(sort.detail.as_deref(), Some("Order by: total"));
    assert_eq!(
        sort.children[0].detail.as_deref(),
        Some("Filter: o.user_id=(1) AND o.total>(5.00)")
    );
}

#[test]
fn a_sqlserver_aggregate_shows_its_grouping() {
    let plan = read_plan(
        Dialect::Sqlserver,
        &json_answer(include_str!("fixtures/sqlserver_group.xml")),
    )
    .unwrap();
    assert_eq!(
        outline(&plan),
        [
            "Compute Scalar",
            "  Stream Aggregate",
            "    Index Scan on orders using orders_user",
        ]
    );
    assert_eq!(
        plan[0].children[0].detail.as_deref(),
        Some("Aggregate \u{b7} Group by: user_id")
    );
}

#[test]
fn sqlserver_names_are_shortened_but_quoted_text_is_kept() {
    let filter = |expression: &str| {
        let xml = format!(
            r#"<ShowPlanXML><QueryPlan><RelOp PhysicalOp="Filter"><Filter><Predicate><ScalarOperator ScalarString="{expression}"/></Predicate></Filter></RelOp></QueryPlan></ShowPlanXML>"#
        );
        read_plan(Dialect::Sqlserver, &json_answer(&xml)).unwrap()[0]
            .detail
            .clone()
            .unwrap()
    };
    assert_eq!(
        filter("[db].[dbo].[orders].[total]&gt;(5)"),
        "Filter: orders.total>(5)"
    );
    assert_eq!(
        filter("[db].[dbo].[my table].[a b] as [t].[a b]=N'[x] isn''t [y]'"),
        "Filter: t.[a b]=N'[x] isn''t [y]'"
    );
    assert_eq!(filter("[Expr1002]&gt;(1)"), "Filter: Expr1002>(1)");
    assert_eq!(filter("[d].[s].[a]]b].[c]=(1)"), "Filter: [a]]b].c=(1)");
    assert_eq!(filter("a[1"), "Filter: a[1", "a bracket that opens no name");
    assert_eq!(filter("'unclosed [x]"), "Filter: 'unclosed [x]");
}

#[test]
fn manual_commit_is_kept_only_where_the_server_holds_it() {
    use crate::Engine;
    assert!(Planner::manual_commit_on(Engine::Postgres, None));
    assert!(Planner::manual_commit_on(
        Engine::Postgres,
        Some(crate::COCKROACH)
    ));
    assert!(!Planner::manual_commit_on(
        Engine::Postgres,
        Some(crate::CRATEDB)
    ));
    assert!(!Planner::manual_commit_on(
        Engine::Mysql,
        Some(crate::DORIS)
    ));
    assert!(!Planner::manual_commit_on(Engine::Redis, None));
}

#[test]
fn trinos_tree_reads_with_its_details_and_estimates() {
    let plan = read_plan(
        Dialect::Trino,
        &json_answer(
            r#"{"id":"10","name":"Output","descriptor":{"columnNames":"[city, _col1]"},
                "details":["_col1 := count"],
                "estimates":[{"outputRowCount":"NaN","cpuCost":0.0}],
                "children":[{"id":"5","name":"Aggregate",
                    "descriptor":{"type":"FINAL","keys":"[city]","hash":""},
                    "estimates":[{"outputRowCount":4.6,"cpuCost":"NaN"}],
                    "children":[{"name":"TableScan","descriptor":{"table":"memory:shop.customers"},
                        "children":[]}]}]}"#,
        ),
    )
    .unwrap();
    assert_eq!(outline(&plan), ["Output", "  Aggregate", "    TableScan"]);
    let aggregate = &plan[0].children[0];
    assert_eq!(
        aggregate.detail.as_deref(),
        Some("type: FINAL\nkeys: [city]"),
        "empty fields left out"
    );
    assert_eq!(aggregate.rows, Some(5));
    assert_eq!(aggregate.cost, None, "NaN is no estimate");
    assert_eq!(plan[0].rows, None);
    assert_eq!(
        plan[0].detail.as_deref(),
        Some("columnNames: [city, _col1]\n_col1 := count")
    );
}
