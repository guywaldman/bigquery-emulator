use bq_engine::Engine;
use serde_json::json;

#[test]
fn dataset_and_routine_lifecycle_errors() {
    let e = Engine::open(None).unwrap();
    assert!(e.create_dataset("p", json!({})).is_err());
    assert!(e.get_dataset("p", "d").is_err());
    e.create_dataset(
        "p",
        json!({"datasetReference":{"datasetId":"d"},"description":"old"}),
    )
    .unwrap();
    assert!(
        e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
            .is_err()
    );
    let updated = e
        .update_dataset(
            "p",
            "d",
            json!({"description":"new","location":"EU"}),
            false,
        )
        .unwrap();
    assert_eq!(updated["description"], "new");
    assert_eq!(updated["location"], "US");
    assert_eq!(e.list_projects().unwrap().len(), 1);
    assert_eq!(e.list_datasets("p").unwrap().len(), 1);
    assert!(e.create_routine("p", "d", json!({})).is_err());
    let routine = json!({"routineReference":{"routineId":"r"},"routineType":"SCALAR_FUNCTION","definitionBody":"1"});
    e.create_routine("p", "d", routine.clone()).unwrap();
    assert!(e.create_routine("p", "d", routine).is_err());
    assert!(e.update_routine("p", "d", "r", json!(null)).is_err());
    assert_eq!(e.list_routines("p", "d").unwrap().len(), 1);
    e.delete_routine("p", "d", "r").unwrap();
    assert!(e.get_routine("p", "d", "r").is_err());
    e.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"n","type":"INTEGER"}]}})).unwrap();
    assert!(e.delete_dataset("p", "d", false).is_err());
    assert!(e.get_table("p", "d", "t").is_ok());
    e.delete_dataset("p", "d", true).unwrap();
    assert!(e.get_dataset("p", "d").is_err());
}

#[test]
fn table_valued_routine_executes_and_preserves_definition() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let routine = json!({"routineReference":{"routineId":"r"},"routineType":"TABLE_VALUED_FUNCTION","arguments":[{"name":"threshold"}],"definitionBody":"SELECT x FROM UNNEST([1, 2, 3]) AS x WHERE x > threshold"});
    e.create_routine("p", "d", routine.clone()).unwrap();
    assert_eq!(
        e.get_routine("p", "d", "r").unwrap()["definitionBody"],
        routine["definitionBody"]
    );
    let result = e
        .query("p", "SELECT x FROM `p.d.r`(1) ORDER BY x", &json!({}))
        .unwrap();
    assert_eq!(result.rows, vec![json!({"x":2}), json!({"x":3})]);
    e.delete_routine("p", "d", "r").unwrap();
    assert!(e.get_routine("p", "d", "r").is_err());
}

#[test]
fn job_dispositions_and_schema_failures() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let schema = json!({"fields":[{"name":"n","type":"INTEGER"}]});
    let rows = [json!({"n":1})];
    let dest = ("p", "d", "t");
    assert!(
        e.write_job_rows(
            "p",
            "d",
            "t",
            &schema,
            &rows,
            &json!({"createDisposition":"CREATE_NEVER"})
        )
        .is_err()
    );
    assert!(
        e.write_job_rows("p", "d", "t", &json!({}), &rows, &json!({}))
            .is_err()
    );
    assert!(
        e.write_job_rows(
            "p",
            "d",
            "t",
            &schema,
            &rows,
            &json!({"writeDisposition":"invalid"})
        )
        .is_err()
    );
    e.write_job_rows("p", "d", "t", &schema, &rows, &json!({}))
        .unwrap();
    assert!(
        e.write_job_rows("p", "d", "t", &schema, &rows, &json!({}))
            .is_err()
    );
    assert_eq!(e.table_row_count("p", "d", "t").unwrap(), 1);
    e.write_job_rows(
        "p",
        "d",
        "t",
        &schema,
        &rows,
        &json!({"writeDisposition":"WRITE_APPEND"}),
    )
    .unwrap();
    assert_eq!(e.table_row_count("p", "d", "t").unwrap(), 2);
    e.write_job_rows(
        "p",
        "d",
        "t",
        &schema,
        &rows,
        &json!({"writeDisposition":"WRITE_TRUNCATE"}),
    )
    .unwrap();
    assert_eq!(e.table_row_count("p", "d", "t").unwrap(), 1);
    assert!(
        e.write_job_rows(
            "p",
            "d",
            "t",
            &json!({"fields":[{"name":"x","type":"STRING"}]}),
            &rows,
            &json!({})
        )
        .is_err()
    );
    assert!(e.copy_job_tables(&[], dest, &json!({})).is_err());
    assert!(e.copy_job_table(dest, dest, &json!({})).is_err());
    assert!(
        e.copy_job_table(
            dest,
            ("p", "d", "missing"),
            &json!({"createDisposition":"CREATE_NEVER"})
        )
        .is_err()
    );
    e.copy_job_table(dest, ("p", "d", "copy"), &json!({}))
        .unwrap();
    assert_eq!(e.table_row_count("p", "d", "copy").unwrap(), 1);
}

#[test]
fn table_schema_and_policy_errors_preserve_state() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    for resource in [
        json!({}),
        json!({"tableReference":{"tableId":"bad"},"schema":{"fields":"invalid"}}),
        json!({"tableReference":{"tableId":"v"},"view":{}}),
        json!({"tableReference":{"tableId":"bad"},"schema":{"fields":[{"type":"INTEGER"}]}}),
    ] {
        assert!(e.create_table("p", "d", resource).is_err());
    }
    let table = json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"n","type":"INTEGER"}]}});
    e.create_table("p", "d", table.clone()).unwrap();
    assert!(e.create_table("p", "d", table).is_err());
    assert!(
        e.update_table("p", "d", "t", json!({"schema":{"fields":[]}}), false)
            .is_err()
    );
    assert_eq!(
        e.get_table("p", "d", "t").unwrap()["schema"]["fields"][0]["name"],
        "n"
    );
    assert!(
        e.iam_policy("p", "d", "t", false, Some(json!({"bindings":"invalid"})))
            .is_err()
    );
    assert!(
        e.iam_policy("p", "d", "t", false, Some(json!({"etag":"stale"})))
            .is_err()
    );
    let policy = e
        .iam_policy("p", "d", "t", false, Some(json!({"bindings":[]})))
        .unwrap();
    assert_eq!(e.iam_policy("p", "d", "t", false, None).unwrap(), policy);
    e.delete_table("p", "d", "t").unwrap();
    assert!(e.delete_table("p", "d", "t").is_err());
}

#[test]
fn invalid_rows_roll_back_batch() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"n","type":"INTEGER"},{"name":"bytes","type":"BYTES"}]}})).unwrap();
    for bad in [json!({"unexpected":1}), json!(5), json!({"bytes":"%%%"})] {
        assert!(e.insert("p", "d", "t", &[json!({"n":1}), bad]).is_err());
        assert_eq!(e.table_row_count("p", "d", "t").unwrap(), 0);
    }
    e.insert("p", "d", "t", &[json!({"n":2,"bytes":"aGk="})])
        .unwrap();
    assert_eq!(e.table_row_count("p", "d", "t").unwrap(), 1);
    e.insert("p", "d", "t", &[json!({"n":3,"bytes":"abc"})])
        .unwrap();
    assert_eq!(
        e.read_table("p", "d", "t", 1, 1).unwrap().rows[0]["bytes"],
        "abc="
    );
}

#[test]
fn dataset_names_and_repeated_table_lifecycle_are_isolated() {
    let e = Engine::open(None).unwrap();
    for d in ["ai", "ml", "obj", "mysql"] {
        e.create_dataset("p", json!({"datasetReference":{"datasetId":d}}))
            .unwrap();
        for n in 0..3 {
            e.query(
                "p",
                &format!("CREATE TABLE `p.{d}.t` AS SELECT {n} AS n"),
                &json!({}),
            )
            .unwrap();
            assert_eq!(
                e.query("p", &format!("SELECT n FROM `p.{d}.t`"), &json!({}))
                    .unwrap()
                    .rows,
                vec![json!({"n":n})]
            );
            e.query("p", &format!("DROP TABLE `p.{d}.t`"), &json!({}))
                .unwrap();
        }
        e.query(
            "p",
            &format!("CREATE TABLE `p.{d}.t` AS SELECT '{d}' AS name"),
            &json!({}),
        )
        .unwrap();
    }
    for d in ["ai", "ml", "obj", "mysql"] {
        assert_eq!(
            e.query("p", &format!("SELECT name FROM `p.{d}.t`"), &json!({}))
                .unwrap()
                .rows,
            vec![json!({"name":d})]
        );
    }
}

#[test]
fn schema_validation_and_numeric_values() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    for field in [
        json!({"name":"n","type":"BOGUS"}),
        json!({"name":"n","type":"INTEGER","mode":"BOGUS"}),
        json!({"name":"n","type":"RECORD"}),
        json!({"name":"n","type":"RECORD","fields":[{"type":"INTEGER"}]}),
    ] {
        assert!(
            e.create_table(
                "p",
                "d",
                json!({"tableReference":{"tableId":"bad"},"schema":{"fields":[field]}})
            )
            .is_err()
        );
    }
    let schema = json!({"fields":[{"name":"n","type":"FLOAT"},{"name":"t","type":"TIME"}]});
    e.create_table(
        "p",
        "d",
        json!({"tableReference":{"tableId":"t"},"schema":schema}),
    )
    .unwrap();
    e.insert("p", "d", "t", &[json!({"n":3,"t":"12:34:56"})])
        .unwrap();
    let result = e.query("p", "SELECT n FROM `p.d.t`", &json!({})).unwrap();
    assert_eq!(result.rows[0]["n"], 3.0);
    e.update_table("p", "d", "t", json!({"schema":{"fields":[{"name":"n","type":"FLOAT"},{"name":"t","type":"TIME"},{"name":"extra","type":"STRING"}]}}), false).unwrap();
    assert_eq!(
        e.get_table("p", "d", "t").unwrap()["schema"]["fields"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
}

#[test]
fn invalid_query_parameter_values_are_rejected() {
    let e = Engine::open(None).unwrap();
    for (kind, value) in [
        ("INT64", "x"),
        ("FLOAT64", "x"),
        ("BOOL", "maybe"),
        ("BYTES", "%%%"),
        ("DATE", "bad"),
        ("TIME", "bad"),
        ("DATETIME", "bad"),
        ("TIMESTAMP", "bad"),
    ] {
        let config = json!({"queryParameters":[{"name":"x","parameterType":{"type":kind},"parameterValue":{"value":value}}]});
        assert!(e.query("p", "SELECT @x", &config).is_err(), "{kind}");
    }
    for parameter in [
        json!({"name":"x","parameterType":{"type":"ARRAY","arrayType":{"type":"INT64"}},"parameterValue":{"arrayValues":"wrong"}}),
        json!({"name":"x","parameterType":{"type":"ARRAY"},"parameterValue":{}}),
        json!({"name":"x","parameterType":{"type":"STRUCT","structTypes":[{"name":"a","type":{"type":"INT64"}}]},"parameterValue":{"structValues":{}}}),
        json!({"name":"x","parameterType":{"type":"UNKNOWN"},"parameterValue":{"value":"x"}}),
    ] {
        assert!(
            e.query("p", "SELECT @x", &json!({"queryParameters":[parameter]}))
                .is_err()
        );
    }
}

#[test]
fn timestamp_parameters_respect_offsets_and_arrays() {
    let e = Engine::open(None).unwrap();
    let config = json!({"queryParameters":[
        {"name":"utc","parameterType":{"type":"TIMESTAMP"},"parameterValue":{"value":"2024-02-29T12:34:56Z"}},
        {"name":"offset","parameterType":{"type":"TIMESTAMP"},"parameterValue":{"value":"2024-02-29T14:34:56+02:00"}},
        {"name":"arr","parameterType":{"type":"ARRAY","arrayType":{"type":"TIMESTAMP"}},"parameterValue":{"arrayValues":[{"value":"2024-02-29T07:34:56-05:00"}]}}
    ]});
    let result = e
        .query(
            "p",
            "SELECT @utc = @offset AS same, @utc = @arr[OFFSET(0)] AS array_same",
            &config,
        )
        .unwrap();
    assert_eq!(result.rows[0], json!({"same":true,"array_same":true}));
}

#[test]
fn routine_validation_and_failed_replacement() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    for extra in [
        json!({"routineType":"PROCEDURE","definitionBody":"1"}),
        json!({"language":"JAVASCRIPT","definitionBody":"1"}),
        json!({}),
        json!({"definitionBody":"1","arguments":[{}]}),
        json!({"definitionBody":"@x"}),
        json!({"definitionBody":"unknown_function(1)"}),
    ] {
        let mut resource = extra;
        resource["routineReference"] = json!({"routineId":"r"});
        assert!(e.create_routine("p", "d", resource).is_err());
        assert!(e.list_routines("p", "d").unwrap().is_empty());
    }
    e.create_routine(
        "p",
        "d",
        json!({"routineReference":{"routineId":"r"},"definitionBody":"1"}),
    )
    .unwrap();
    assert!(
        e.update_routine(
            "p",
            "d",
            "r",
            json!({"definitionBody":"unknown_function(1)"})
        )
        .is_err()
    );
    assert_eq!(e.get_routine("p", "d", "r").unwrap()["definitionBody"], "1");
}

#[test]
fn schema_updates_validate_existing_fields_and_nested_layout() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    let fields = json!([{"name":"s","type":"RECORD","fields":[{"name":"a","type":"INTEGER"}]},{"name":"n","type":"INTEGER"}]);
    e.create_table(
        "p",
        "d",
        json!({"tableReference":{"tableId":"t"},"schema":{"fields":fields}}),
    )
    .unwrap();
    for fields in [
        json!([{"name":"s","type":"RECORD","fields":[{"name":"a","type":"INTEGER"}]},{"name":"n","type":"STRING"}]),
        json!([{"name":"s","type":"RECORD","fields":[{"name":"a","type":"INTEGER"}]},{"name":"n","type":"INTEGER"},{"name":"x","type":"STRING","mode":"REQUIRED"}]),
        json!([{"name":"s","type":"RECORD","fields":[{"name":"a","type":"INTEGER"},{"name":"x","type":"STRING","mode":"REPEATED"}]},{"name":"n","type":"INTEGER"}]),
    ] {
        assert!(
            e.update_table("p", "d", "t", json!({"schema":{"fields":fields}}), false)
                .is_err()
        );
    }
    e.update_table("p", "d", "t", json!({"schema":{"fields":[{"name":"s","type":"STRUCT","fields":[{"name":"a","type":"INT64"},{"name":"b","type":"STRING"}]},{"name":"n","type":"INT64"}]}}), false).unwrap();
    assert_eq!(
        e.get_table("p", "d", "t").unwrap()["schema"]["fields"][0]["fields"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[cfg(feature = "geo")]
#[test]
fn geography_invalid_nested_values_are_atomic() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"g","type":"GEOGRAPHY"},{"name":"points","type":"GEOGRAPHY","mode":"REPEATED"},{"name":"place","type":"RECORD","fields":[{"name":"g","type":"GEOGRAPHY"}]}]}})).unwrap();
    for bad in [
        json!({"g":1}),
        json!({"points":"POINT (1 2)"}),
        json!({"place":5}),
        json!({"place":{"g":false}}),
        json!(7),
    ] {
        assert!(e.insert("p", "d", "t", &[bad]).is_err());
        assert_eq!(e.table_row_count("p", "d", "t").unwrap(), 0);
    }
    e.insert(
        "p",
        "d",
        "t",
        &[json!({"g":null,"points":[],"place":{"g":null}})],
    )
    .unwrap();
    assert_eq!(e.table_row_count("p", "d", "t").unwrap(), 1);
}

#[test]
fn query_errors_are_safe_and_identify_missing_columns() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"field_1","type":"INTEGER"}]}})).unwrap();
    let sql = "SELECT grp, COUNT(*) FROM d.t GROUP BY grp";
    let message = e.query("p", sql, &json!({})).err().unwrap().to_string();
    assert_eq!(message, "Unrecognized name: grp at [1:8]");
    let view = json!({"tableReference":{"tableId":"v"},"view":{"query":sql}});
    let message = e.create_table("p", "d", view).err().unwrap().to_string();
    assert_eq!(message, "Unrecognized name: grp at [1:8]");
    let message = e
        .query("p", "SELECT no_such_function(1)", &json!({}))
        .err()
        .unwrap()
        .to_string();
    assert!(
        !message.contains("DuckDB")
            && !message.contains("Catalog Error")
            && !message.contains("SELECT")
    );
}

#[test]
fn query_error_categories() {
    use bq_engine::Error;
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.create_table("p", "d", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"x","type":"INTEGER"}]}})).unwrap();
    assert!(
        matches!(e.query("p", "SELECT * FROM d.missing", &json!({})), Err(Error::NotFound(message)) if message == "Not found: Table p:d.missing was not found in location US")
    );
    for (query, expected) in [
        (
            "SELECT x FROM d.t a JOIN d.t b ON a.x=b.x",
            "Column name x is ambiguous at [1:8]",
        ),
        (
            "SELECT x, COUNT(*) FROM d.t",
            "SELECT list expression references column x which is neither grouped nor aggregated at [1:8]",
        ),
        (
            "SELECT ABS('bad')",
            "No matching signature for function or operator",
        ),
        ("SELECT FROM", "Syntax error in query"),
        (
            "SELECT no_such_function(1)",
            "Function not found: no_such_function",
        ),
        ("SELECT [1][OFFSET(3)]", "Array index 3 is out of bounds"),
        (
            "SELECT CAST('999999999999999999999999999999999999999999999999999999999999999999999999999999' AS BIGNUMERIC)",
            "Invalid or overflowing BIGNUMERIC value",
        ),
        ("SELECT 1/0", "Division by zero"),
        (
            "SELECT JSON '1' = JSON '1'",
            "JSON values are not comparable",
        ),
    ] {
        assert!(
            matches!(e.query("p", query, &json!({})), Err(Error::InvalidQuery(message)) if message == expected),
            "{query}"
        );
    }
}

#[test]
fn resource_error_messages_and_query_translation() {
    use bq_engine::Error;
    let e = Engine::open(None).unwrap();
    assert!(
        matches!(e.get_dataset("p", "d"), Err(Error::NotFound(s)) if s == "Not found: Dataset p:d")
    );
    let dataset = json!({"datasetReference":{"datasetId":"d"}});
    e.create_dataset("p", dataset.clone()).unwrap();
    assert!(
        matches!(e.create_dataset("p", dataset), Err(Error::Conflict(s)) if s == "Already Exists: Dataset p:d")
    );
    assert!(
        matches!(e.get_table("p", "d", "t"), Err(Error::NotFound(s)) if s == "Not found: Table p:d.t")
    );
    let table = json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"x","type":"INTEGER"}]}});
    e.create_table("p", "d", table.clone()).unwrap();
    assert!(
        matches!(e.create_table("p", "d", table), Err(Error::Conflict(s)) if s == "Already Exists: Table p:d.t")
    );
    assert!(
        matches!(e.get_routine("p", "d", "r"), Err(Error::NotFound(s)) if s == "Not found: Routine p:d.r")
    );
    let routine = json!({"routineReference":{"routineId":"r"},"routineType":"SCALAR_FUNCTION","definitionBody":"1"});
    e.create_routine("p", "d", routine.clone()).unwrap();
    assert!(
        matches!(e.create_routine("p", "d", routine), Err(Error::Conflict(s)) if s == "Already Exists: Routine p:d.r")
    );
    assert!(
        matches!(e.query("p", "SELECT * FROM test.missing", &json!({})), Err(Error::NotFound(s)) if s == "Not found: Table p:test.missing was not found in location US")
    );
    assert!(
        matches!(e.query("p", "SELECT * FROM missing", &json!({})), Err(Error::InvalidQuery(s)) if s == "Table \"missing\" must be qualified with a dataset (e.g. dataset.table).")
    );
    assert!(matches!(
        e.query("p", "SELECT 'unterminated", &json!({})),
        Err(Error::InvalidQuery(_))
    ));
}

#[test]
fn invalid_function_signature_reports_user_function() {
    let engine = Engine::open(None).unwrap();
    let error = engine
        .query("p", "SELECT RAND(3)", &json!({}))
        .err()
        .unwrap();
    assert!(
        matches!(error, bq_engine::Error::InvalidQuery(message) if message == "No matching signature for function RAND")
    );
}

#[test]
fn create_schema_and_ctas_share_dataset_catalog() {
    let e = Engine::open(None).unwrap();
    for id in ["bad-name", "a.b", "", "bad; SELECT 1", &"x".repeat(1025)] {
        assert!(
            e.create_dataset("p", json!({"datasetReference":{"datasetId":id}}))
                .is_err(),
            "{id}"
        );
    }
    e.query("p", "CREATE SCHEMA IF NOT EXISTS bench", &json!({}))
        .unwrap();
    e.query("p", "CREATE SCHEMA IF NOT EXISTS bench", &json!({}))
        .unwrap();
    assert!(e.get_dataset("p", "bench").is_ok());
    assert!(e.query("p", "CREATE SCHEMA bench", &json!({})).is_err());
    assert!(
        e.query("p", "CREATE SCHEMA `bad-name`", &json!({}))
            .is_err()
    );
    e.query("p", "CREATE TABLE bench.users AS SELECT x AS id, MOD(x,100) AS region FROM UNNEST(GENERATE_ARRAY(1,10000)) x", &json!({})).unwrap();
    assert!(e.get_table("p", "bench", "users").is_ok());
    let result = e
        .query("p", "SELECT COUNT(*) AS n FROM bench.users", &json!({}))
        .unwrap();
    assert_eq!(result.rows[0]["n"], 10000);
    for sql in [
        "INSERT INTO bench.users VALUES (10001,42)",
        "UPDATE bench.users SET region=43 WHERE id=10001",
        "DELETE FROM bench.users WHERE id=10001",
    ] {
        e.query("p", sql, &json!({}))
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
    }
}

#[test]
fn schema_drop_and_recreate() {
    let e = Engine::open(None).unwrap();
    let run = |sql| e.query("p", sql, &json!({}));
    for sql in [
        "CREATE SCHEMA 'bad'",
        "CREATE SCHEMA \"bad\"",
        "DROP SCHEMA IF EXISTS 'bad'",
        "DROP SCHEMA IF EXISTS `bad-name`",
        "DROP SCHEMA IF EXISTS `p.bad.name`",
        "DROP SCHEMA IF EXISTS ``",
    ] {
        assert!(run(sql).is_err(), "{sql}");
    }
    assert!(run("DROP SCHEMA missing").is_err());
    run("DROP SCHEMA IF EXISTS missing").unwrap();
    run("CREATE SCHEMA `other-project.data`").unwrap();
    assert!(e.get_dataset("other-project", "data").is_ok());
    e.create_table(
        "other-project",
        "data",
        json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"x","type":"INT64"}]}}),
    )
    .unwrap();
    assert!(run("DROP SCHEMA `other-project.data` RESTRICT").is_err());
    assert!(e.get_table("other-project", "data", "t").is_ok());
    run("DROP SCHEMA `other-project.data` CASCADE;").unwrap();
    assert!(e.get_dataset("other-project", "data").is_err());
    run("DROP SCHEMA IF EXISTS `other-project.data` CASCADE").unwrap();
    run("CREATE SCHEMA `other-project.data`").unwrap();
    assert!(e.get_dataset("other-project", "data").is_ok());
    assert!(e.get_table("other-project", "data", "t").is_err());
    run("DROP SCHEMA `other-project.data`").unwrap();
}

#[test]
fn query_errors_preserve_safe_function_diagnostics() {
    let e = Engine::open(None).unwrap();
    for (sql, expected) in [
        (
            "SELECT REGEXP_INSTR('a', 'a', 0)",
            "Invalid REGEXP_INSTR argument",
        ),
        (
            "SELECT REGEXP_INSTR('a', '[')",
            "Invalid regular expression",
        ),
    ] {
        let error = e.query("p", sql, &json!({})).err().unwrap().to_string();
        assert_eq!(error, expected, "{sql}");
    }
}

#[test]
fn load_interval_bytes_timestamp_and_range_values() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.create_table("p", "d", json!({"tableReference":{"tableId":"typed"},"schema":{"fields":[
        {"name":"duration","type":"INTERVAL"}, {"name":"bytes","type":"BYTES"},
        {"name":"ts","type":"TIMESTAMP"}, {"name":"r","type":"RANGE","rangeElementType":{"type":"DATE"}}
    ]}})).unwrap();
    e.insert("p", "d", "typed", &[json!({"duration":"P7Y11M9DT4H15M37.123456S","bytes":"DQo=\n","ts":1565357902.017896,"r":"[2020-01-01, 2020-02-01)"})]).unwrap();
    let result = e
        .query(
            "p",
            "SELECT bytes, ts, RANGE_START(r) AS start FROM `p.d.typed`",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.rows.len(), 1);
    assert_eq!(result.rows[0]["bytes"], "DQo=");
    assert_eq!(result.rows[0]["start"], "2020-01-01");
    e.insert(
        "p",
        "d",
        "typed",
        &[json!({"duration":"P-10000Y0M-3660000DT-87840000H0M0S"})],
    )
    .unwrap();
    let result = e
        .query(
            "p",
            "SELECT EXTRACT(HOUR FROM duration) AS h FROM `p.d.typed` WHERE bytes IS NULL",
            &json!({}),
        )
        .unwrap();
    assert_eq!(result.rows[0]["h"], -87840000);
    let rows = e.read_table("p", "d", "typed", 0, 10).unwrap();
    assert_eq!(rows.schema["fields"][0]["type"], "INTERVAL");
    assert_eq!(rows.rows[0]["duration"], "7-11 9 4:15:37.123456");
    assert_eq!(rows.rows[1]["duration"], "-10000-0 -3660000 -87840000:0:0");
}

#[test]
fn omitted_fields_use_column_defaults() {
    let e = Engine::open(None).unwrap();
    e.create_dataset("p", json!({"datasetReference":{"datasetId":"d"}}))
        .unwrap();
    e.create_table(
        "p",
        "d",
        json!({"tableReference":{"tableId":"defaults"},"schema":{"fields":[
            {"name":"username","type":"STRING","defaultValueExpression":"'FOO'"},
            {"name":"created","type":"TIMESTAMP","defaultValueExpression":"CURRENT_TIMESTAMP"}
        ]}}),
    )
    .unwrap();
    let table = e.get_table("p", "d", "defaults").unwrap();
    assert_eq!(
        table["schema"]["fields"][1]["defaultValueExpression"],
        "CURRENT_TIMESTAMP"
    );
    e.insert(
        "p",
        "d",
        "defaults",
        &[
            json!({"username":"john"}),
            json!({"created":"2015-12-01 00:00:00+00"}),
            json!({"username":null}),
        ],
    )
    .unwrap();
    let rows = e.read_table("p", "d", "defaults", 0, 10).unwrap().rows;
    assert!(!rows[0]["created"].is_null());
    assert_eq!(rows[1]["username"], "FOO");
    assert!(rows[2]["username"].is_null());
}
