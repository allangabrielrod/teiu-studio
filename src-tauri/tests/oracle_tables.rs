//! The table editor, structure, diagram and SQL inserts of Oracle, against the
//! server of `dev/docker-compose.yml`. Without one these tests are skipped,
//! except under CI.

use std::sync::Arc;
use std::time::Duration;

use teiu_studio_lib::drivers::oracle::OracleSession;
use teiu_studio_lib::drivers::{
    ALL_ROWS, Change, ColumnDefinition, ColumnValue, Engine, Environment, ErrorKind, Profile,
    QueryEvent, Session, SslMode, TableData, TableRef,
};
use teiu_studio_lib::export::{ExportOptions, ExportSource, Format, export};
use tokio::sync::watch;

const PORT: u16 = 51521;

fn server_answers() -> bool {
    let address = ([127, 0, 0, 1], PORT).into();
    let answers = std::net::TcpStream::connect_timeout(&address, Duration::from_secs(2)).is_ok();
    assert!(
        answers || std::env::var_os("CI").is_none(),
        "the Oracle test server does not answer"
    );
    if !answers {
        eprintln!("skipped: no Oracle server on port {PORT}");
    }
    answers
}

macro_rules! need_server {
    () => {
        if !server_answers() {
            return;
        }
    };
}

fn profile() -> Profile {
    Profile {
        id: "o".into(),
        name: "shop".into(),
        engine: Engine::Oracle,
        host: "127.0.0.1".into(),
        port: PORT,
        database: "FREEPDB1".into(),
        user: "teiu".into(),
        ssl: SslMode::Off,
        environment: Environment::Development,
        read_only: false,
        ssh: None,
        oracle: None,
        mongo: None,
        redis: None,
    }
}

async fn open(profile: Profile) -> OracleSession {
    OracleSession::connect(profile, "teiu".into())
        .await
        .unwrap()
}

async fn run(session: &OracleSession, sql: &str) -> Vec<Vec<Option<String>>> {
    let mut rows = Vec::new();
    session
        .execute(sql, 1000, &mut |event| {
            if let QueryEvent::Rows { rows: more } = event {
                rows.extend(more);
            }
        })
        .await
        .unwrap_or_else(|e| panic!("{e:?}\n{}", &sql[..sql.len().min(3000)]));
    rows
}

/// Objects of one test, `{}` in their names replaced by a suffix of its own.
struct Scratch {
    session: OracleSession,
    suffix: String,
    drops: Vec<String>,
}

impl Scratch {
    async fn new() -> Self {
        Self {
            session: open(profile()).await,
            suffix: uuid::Uuid::new_v4().simple().to_string()[..10].to_uppercase(),
            drops: Vec::new(),
        }
    }

    fn named(&self, sql: &str) -> String {
        sql.replace("{}", &self.suffix)
    }

    async fn run(&self, sql: &str) -> Vec<Vec<Option<String>>> {
        run(&self.session, &self.named(sql)).await
    }

    async fn create(&mut self, drop: &str, sql: &str) {
        self.run(sql).await;
        self.drops.push(self.named(drop));
    }

    async fn table(&mut self, name: &str, columns: &str) -> TableRef {
        let drop = format!("DROP TABLE {name} PURGE");
        // JSON cannot be kept in `SYSTEM`, the default of the test user.
        let sql = format!("CREATE TABLE {name} ({columns}) TABLESPACE sysaux");
        self.create(&drop, &sql).await;
        self.reference(name)
    }

    fn reference(&self, name: &str) -> TableRef {
        TableRef {
            database: "FREEPDB1".into(),
            schema: "TEIU".into(),
            name: self.named(name).to_uppercase(),
        }
    }

    async fn load(&self, table: &TableRef) -> TableData {
        self.session.table_rows(table, "", 1000).await.unwrap()
    }

    async fn apply(
        &self,
        table: &TableRef,
        changes: &[Change],
    ) -> teiu_studio_lib::drivers::Result<()> {
        self.session
            .apply_changes(table, changes, &mut |_| {})
            .await
    }

    async fn drop_all(self) {
        for drop in self.drops.iter().rev() {
            run(&self.session, drop).await;
        }
    }
}

fn value(column: &str, value: Option<&str>) -> ColumnValue {
    ColumnValue {
        column: column.into(),
        value: value.map(str::to_owned),
    }
}

/// The values of a loaded row, without the ones that arrived cut.
fn loaded(data: &TableData, row: usize) -> Vec<ColumnValue> {
    data.columns
        .iter()
        .enumerate()
        .filter(|(at, _)| !data.clipped.contains(&(row, *at)))
        .map(|(at, c)| value(&c.name, data.rows[row][at].as_deref()))
        .collect()
}

fn key(id: &str) -> Vec<ColumnValue> {
    vec![value("ID", Some(id))]
}

/// Every type the editor writes, with a plain row, a hard one and an empty one.
const TYPES: &str = "id NUMBER PRIMARY KEY, n NUMBER, bf BINARY_FLOAT, bd BINARY_DOUBLE, \
    vc VARCHAR2(4000), ch CHAR(5), nv NVARCHAR2(200), nc NCHAR(3), cl CLOB, ncl NCLOB, d DATE, \
    ts TIMESTAMP(9), tz TIMESTAMP(6) WITH TIME ZONE, ltz TIMESTAMP(6) WITH LOCAL TIME ZONE, \
    ym INTERVAL YEAR(4) TO MONTH, ds INTERVAL DAY(5) TO SECOND(6), r RAW(2000), bl BLOB, \
    b BOOLEAN, j JSON";

const HARD_ROW: &str = "DECLARE long_text CLOB; long_bytes BLOB; BEGIN \
    DBMS_LOB.CREATETEMPORARY(long_bytes, TRUE); \
    FOR i IN 1..600 LOOP \
      long_text := long_text || 'it''s &x ' || CHR(10) || '/' || CHR(10) || 'é;--' || CHR(13); \
      DBMS_LOB.WRITEAPPEND(long_bytes, 16, HEXTORAW('000102030405060708090A0B0C0D0EFF')); \
    END LOOP; \
    INSERT INTO {t} VALUES (2, -12345678901234567890.000000000123, BINARY_FLOAT_INFINITY, \
      BINARY_DOUBLE_NAN, 'a''b' || CHR(10) || '/' || CHR(10) || CHR(10) || '&v \\ q''[x]' \
      || CHR(9) || CHR(0) || UNISTR('\\D83D\\DE00 \\2028'), 'a ', \
      UNISTR('\\65E5\\D83D\\DE00''\\000A'), UNISTR('\\00E9'), long_text, \
      TO_NCLOB(UNISTR('\\65E5\\672C')) , TO_DATE('-0044-03-15 12:00:00', 'SYYYY-MM-DD HH24:MI:SS'), \
      TIMESTAMP '2026-01-31 23:59:59.123456789', \
      TIMESTAMP '2026-11-01 01:30:00.5 America/New_York', \
      TIMESTAMP '2026-06-01 10:00:00 +05:45', INTERVAL '-1234-11' YEAR(4) TO MONTH, \
      INTERVAL '-12345 23:59:59.999999' DAY(5) TO SECOND(6), HEXTORAW('00FF10'), long_bytes, \
      TRUE, JSON('{\"b\": 1.50, \"a\": [null, \"&\\n\"]}')); END;";

async fn types_table(scratch: &mut Scratch, name: &str) -> TableRef {
    scratch.table(name, TYPES).await
}

async fn fill(scratch: &Scratch, name: &str) {
    let insert = "INSERT INTO {t} VALUES (1, .5, 1.25, 1E300d, 'Ana', 'abc', 'x', 'y', 'clob', \
        'nclob', DATE '2026-01-31', TIMESTAMP '2026-01-31 10:20:30', \
        TIMESTAMP '2026-01-31 10:20:30 -03:00', TIMESTAMP '2026-01-31 10:20:30 +00:00', \
        INTERVAL '1-2' YEAR TO MONTH, INTERVAL '3 04:05:06' DAY TO SECOND, HEXTORAW('AB'), \
        TO_BLOB(HEXTORAW('CD')), FALSE, JSON('[1]'))";
    scratch.run(&insert.replace("{t}", name)).await;
    scratch.run(&HARD_ROW.replace("{t}", name)).await;
    let nulls =
        format!("INSERT INTO {name} (id, cl, bl) VALUES (3, EMPTY_CLOB(), EMPTY_BLOB());\nCOMMIT");
    scratch.run(&nulls).await;
}

/// The ids of the rows that are not the same, byte for byte, in both tables.
async fn differences(scratch: &Scratch, source: &str, copy: &str) -> Vec<Vec<Option<String>>> {
    let same = |column: &str, test: &str| {
        let test = test.replace("{a}", &format!("a.{column}"));
        let test = test.replace("{b}", &format!("b.{column}"));
        // A comparison with `NULL` is neither true nor false.
        format!(
            "CASE WHEN (a.{column} IS NULL AND b.{column} IS NULL) OR {test} THEN 1 ELSE 0 END = 1"
        )
    };
    let dumped = [
        "n", "bf", "bd", "vc", "ch", "nv", "nc", "d", "ts", "tz", "ltz", "ym", "ds", "r",
    ];
    let mut tests: Vec<String> = dumped
        .iter()
        .map(|c| same(c, "DUMP({a}) = DUMP({b})"))
        .collect();
    for column in ["cl", "ncl", "bl"] {
        tests.push(same(column, "DBMS_LOB.COMPARE({a}, {b}) = 0"));
    }
    tests.push(same("b", "{a} = {b}"));
    tests.push(same(
        "j",
        "JSON_SERIALIZE({a} EXTENDED) = JSON_SERIALIZE({b} EXTENDED)",
    ));
    let sql = format!(
        "SELECT NVL(a.id, b.id) FROM {source} a FULL JOIN {copy} b ON a.id = b.id \
         WHERE a.id IS NULL OR b.id IS NULL OR NOT ({}) ORDER BY 1",
        tests.join(" AND ")
    );
    scratch.run(&sql).await
}

#[tokio::test]
async fn inserts_the_loaded_text_of_every_type_as_it_was() {
    need_server!();
    // Arrange
    let mut scratch = Scratch::new().await;
    types_table(&mut scratch, "src_{}").await;
    let copy = types_table(&mut scratch, "dst_{}").await;
    fill(&scratch, "src_{}").await;
    let source = scratch.load(&scratch.reference("src_{}")).await;
    scratch.load(&copy).await;
    // The clipped long values and the long blob are more than the editor writes.
    let changes: Vec<Change> = [0, 2]
        .iter()
        .map(|&row| Change::Insert {
            values: loaded(&source, row),
        })
        .collect();

    // Act
    scratch.apply(&copy, &changes).await.unwrap();

    // Assert
    let differ = differences(&scratch, "src_{}", "dst_{}").await;
    assert_eq!(differ, [[Some("2".to_owned())]]);
    scratch.drop_all().await;
}

#[tokio::test]
async fn deletes_rows_that_still_hold_every_loaded_value() {
    need_server!();
    // Arrange
    let mut scratch = Scratch::new().await;
    let table = types_table(&mut scratch, "t_{}").await;
    fill(&scratch, "t_{}").await;
    let data = scratch.load(&table).await;
    let changes: Vec<Change> = (0..data.rows.len())
        .map(|row| Change::Delete {
            key: vec![value("ID", data.rows[row][0].as_deref())],
            old: loaded(&data, row),
        })
        .collect();

    // Act
    let result = scratch.apply(&table, &changes).await;

    // Assert
    result.unwrap();
    let count = scratch.run("SELECT COUNT(*) FROM t_{}").await;
    assert_eq!(count[0][0].as_deref(), Some("0"));
    scratch.drop_all().await;
}

async fn orders(scratch: &mut Scratch) -> TableRef {
    let table = scratch
        .table(
            "o_{}",
            "id NUMBER PRIMARY KEY, name VARCHAR2(20), total NUMBER(10, 2)",
        )
        .await;
    scratch
        .run("INSERT INTO o_{} VALUES (1, 'Ana', 10);\nCOMMIT")
        .await;
    table
}

async fn names(scratch: &Scratch) -> Vec<Vec<Option<String>>> {
    scratch.run("SELECT name FROM o_{} ORDER BY id").await
}

fn rename(old: &str, new: &str) -> Change {
    Change::Update {
        key: key("1"),
        values: vec![value("NAME", Some(new))],
        old: vec![value("NAME", Some(old))],
    }
}

#[tokio::test]
async fn updates_a_row() {
    need_server!();
    // Arrange
    let mut scratch = Scratch::new().await;
    let table = orders(&mut scratch).await;
    scratch.load(&table).await;

    // Act
    scratch
        .apply(&table, &[rename("Ana", "Bia")])
        .await
        .unwrap();

    // Assert
    assert_eq!(names(&scratch).await, [[Some("Bia".to_owned())]]);
    scratch.drop_all().await;
}

#[tokio::test]
async fn applies_nothing_when_a_row_changed_since_it_was_loaded() {
    need_server!();
    // Arrange
    let mut scratch = Scratch::new().await;
    let table = orders(&mut scratch).await;
    scratch.load(&table).await;
    scratch
        .run("UPDATE o_{} SET name = 'Ana ' WHERE id = 1;\nCOMMIT")
        .await;
    let changes = [
        rename("Ana", "Bia"),
        Change::Insert {
            values: vec![value("ID", Some("2"))],
        },
    ];

    // Act
    let result = scratch.apply(&table, &changes).await;

    // Assert
    assert!(result.is_err());
    assert_eq!(names(&scratch).await, [[Some("Ana ".to_owned())]]);
    scratch.drop_all().await;
}

#[tokio::test]
async fn gives_up_on_a_row_locked_by_another_transaction() {
    need_server!();
    // Arrange
    let mut scratch = Scratch::new().await;
    let table = orders(&mut scratch).await;
    scratch.load(&table).await;
    // Left open in the editor.
    scratch.run("UPDATE o_{} SET total = 11 WHERE id = 1").await;

    // Act
    let result = scratch.apply(&table, &[rename("Ana", "Bia")]).await;

    // Assert
    assert!(result.unwrap_err().hint.is_some());
    scratch.run("ROLLBACK").await;
    scratch.drop_all().await;
}

#[tokio::test]
async fn refuses_changes_while_writing_is_not_enabled() {
    need_server!();
    // Arrange
    let mut scratch = Scratch::new().await;
    let table = orders(&mut scratch).await;
    let production = open(Profile {
        environment: Environment::Production,
        ..profile()
    })
    .await;
    production.table_rows(&table, "", 10).await.unwrap();

    // Act
    let result = production
        .apply_changes(&table, &[rename("Ana", "Bia")], &mut |_| {})
        .await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
    scratch.drop_all().await;
}

#[tokio::test]
async fn filters_the_rows() {
    need_server!();
    // Arrange
    let mut scratch = Scratch::new().await;
    let table = orders(&mut scratch).await;

    // Act
    let data = scratch
        .session
        .table_rows(&table, "UPPER(name) = 'ANA' -- her", 10)
        .await
        .unwrap();

    // Assert
    assert_eq!(data.rows.len(), 1);
    scratch.drop_all().await;
}

/// A function that writes from a query, in a transaction of its own.
async fn writer(scratch: &mut Scratch) {
    scratch
        .create(
            "DROP FUNCTION w_{}",
            "CREATE FUNCTION w_{} RETURN NUMBER IS PRAGMA AUTONOMOUS_TRANSACTION; \
             BEGIN INSERT INTO o_{} VALUES (2, 'x', 0); COMMIT; RETURN 1; END;",
        )
        .await;
}

#[tokio::test]
async fn refuses_a_filter_that_names_a_function_of_a_user() {
    need_server!();
    // Arrange
    let mut scratch = Scratch::new().await;
    let table = orders(&mut scratch).await;
    writer(&mut scratch).await;
    // No parentheses, so it reads like a column.
    let filter = scratch.named("w_{} = 1");

    // Act
    let result = scratch.session.table_rows(&table, &filter, 10).await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
    assert_eq!(names(&scratch).await.len(), 1);
    scratch.drop_all().await;
}

#[tokio::test]
async fn refuses_a_filter_on_a_view_that_calls_a_function_of_a_user() {
    need_server!();
    // Arrange
    let mut scratch = Scratch::new().await;
    let table = orders(&mut scratch).await;
    writer(&mut scratch).await;
    scratch
        .create(
            "DROP VIEW v_{}",
            "CREATE VIEW v_{} AS SELECT w_{} n FROM dual",
        )
        .await;
    let filter = scratch.named("id IN (SELECT n FROM v_{})");

    // Act
    let result = scratch.session.table_rows(&table, &filter, 10).await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
    scratch.drop_all().await;
}

#[tokio::test]
async fn reads_the_structure_of_a_table() {
    need_server!();
    // Arrange
    let session = open(profile()).await;
    let table = TableRef {
        database: "FREEPDB1".into(),
        schema: "TEIU".into(),
        name: "ORDERS".into(),
    };

    // Act
    let structure = session.table_structure(&table).await.unwrap();

    // Assert
    let customer = structure
        .columns
        .iter()
        .find(|c| c.name == "CUSTOMER_ID")
        .unwrap();
    assert_eq!(customer.references, ["CUSTOMERS.ID"]);
    assert!(structure.indexes.iter().any(|i| i.name == "ORDERS_STATUS"));
}

#[tokio::test]
async fn reads_the_relations_of_a_schema() {
    need_server!();
    // Arrange
    let session = open(profile()).await;

    // Act
    let diagram = session.schema_diagram("FREEPDB1", "TEIU").await.unwrap();

    // Assert
    assert!(
        diagram
            .relations
            .iter()
            .any(|r| r.table == "ORDERS" && r.target == "CUSTOMERS")
    );
}

#[tokio::test]
async fn adds_a_column_with_its_default_to_the_rows_already_there() {
    need_server!();
    // Arrange
    let mut scratch = Scratch::new().await;
    let table = orders(&mut scratch).await;
    let column = ColumnDefinition {
        name: "placed".into(),
        data_type: "date".into(),
        nullable: true,
        default: Some("2026-01-31".into()),
    };

    // Act
    scratch
        .session
        .add_column(&table, &column, &mut |_| {})
        .await
        .unwrap();

    // Assert
    let found = scratch
        .run("SELECT TO_CHAR(placed, 'YYYY-MM-DD') FROM o_{}")
        .await;
    assert_eq!(found, [[Some("2026-01-31".to_owned())]]);
    scratch.drop_all().await;
}

#[tokio::test]
async fn refuses_a_default_longer_than_the_new_column() {
    need_server!();
    // Arrange
    let mut scratch = Scratch::new().await;
    let table = orders(&mut scratch).await;
    let column = ColumnDefinition {
        name: "code".into(),
        data_type: "varchar2(2)".into(),
        nullable: true,
        default: Some("abc".into()),
    };

    // Act
    let result = scratch
        .session
        .add_column(&table, &column, &mut |_| {})
        .await;

    // Assert
    assert!(result.is_err());
    scratch.drop_all().await;
}

async fn inserts(session: OracleSession, table: &str) -> String {
    let path = std::env::temp_dir().join(format!("teiu-oracle-{}.sql", uuid::Uuid::new_v4()));
    let options = ExportOptions {
        format: Format::Sql,
        column_names: true,
        guard_formulas: false,
        engine: Engine::Oracle,
    };
    let source = ExportSource::Table {
        schema: "TEIU".into(),
        table: table.into(),
    };
    let (_keep, cancel) = watch::channel(false);
    export(&path, source, options, Some(Arc::new(session)), cancel)
        .await
        .unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    text
}

#[tokio::test]
async fn replays_the_inserts_of_every_type_as_they_were() {
    need_server!();
    // Arrange
    let mut scratch = Scratch::new().await;
    types_table(&mut scratch, "src_{}").await;
    types_table(&mut scratch, "dst_{}").await;
    fill(&scratch, "src_{}").await;
    // A session whose own settings would misread a date or a decimal.
    scratch
        .run("ALTER SESSION SET NLS_NUMERIC_CHARACTERS = ',.';\nALTER SESSION SET NLS_DATE_FORMAT = 'DD/MM/YY'")
        .await;
    scratch.run("ALTER SESSION SET TIME_ZONE = '-07:00'").await;
    let file = inserts(open(profile()).await, &scratch.named("SRC_{}")).await;
    let file = file.replace(&scratch.named("\"SRC_{}\""), &scratch.named("\"DST_{}\""));

    // Act
    scratch.run(&file).await;

    // Assert
    let differ = differences(&scratch, "src_{}", "dst_{}").await;
    assert_eq!(differ, Vec::<Vec<Option<String>>>::new());
    assert!(
        file.lines().all(|line| line.len() < 2500),
        "a line is too long for SQL*Plus"
    );
    scratch.drop_all().await;
}

#[tokio::test]
async fn replays_the_inserts_of_other_types() {
    need_server!();
    // Arrange
    let mut scratch = Scratch::new().await;
    let columns = "id NUMBER PRIMARY KEY, v VECTOR(3, FLOAT32), lg LONG, \
                   twice NUMBER GENERATED ALWAYS AS (id * 2), secret NUMBER INVISIBLE, \
                   big CLOB";
    scratch.table("src_{}", columns).await;
    scratch.table("dst_{}", columns).await;
    scratch
        .run(
            "DECLARE c CLOB; BEGIN FOR i IN 1..5000 LOOP c := c || 'abcdefghij klmnopqrst&' \
             || CHR(10); END LOOP; INSERT INTO src_{} (id, v, lg, secret, big) VALUES \
             (1, TO_VECTOR('[1.5, -2, 3e-7]'), \
             RPAD('long ', 9000, 'y'), 7, c); COMMIT; END;",
        )
        .await;
    let file = inserts(open(profile()).await, &scratch.named("SRC_{}")).await;
    let file = file.replace(&scratch.named("\"SRC_{}\""), &scratch.named("\"DST_{}\""));

    // Act
    scratch.run(&file).await;

    // Assert
    let found = scratch
        .run(
            "SELECT DBMS_LOB.COMPARE(a.big, b.big), a.secret - b.secret, \
             DBMS_LOB.COMPARE(FROM_VECTOR(a.v RETURNING CLOB), FROM_VECTOR(b.v RETURNING CLOB)) \
             FROM src_{} a JOIN dst_{} b ON a.id = b.id",
        )
        .await;
    let zero = Some("0".to_owned());
    assert_eq!(found, [[zero.clone(), zero.clone(), zero]]);
    // A `LONG` cannot be compared by the server.
    let long = scratch
        .run("SELECT lg FROM src_{};\nSELECT lg FROM dst_{}")
        .await;
    assert_eq!(long[0], long[1]);
    scratch.drop_all().await;
}

#[tokio::test]
async fn reads_every_row_with_the_largest_limit() {
    need_server!();
    // Arrange
    let mut scratch = Scratch::new().await;
    let table = scratch.table("all_{}", "id NUMBER PRIMARY KEY").await;
    scratch
        .run("INSERT INTO all_{} SELECT LEVEL FROM dual CONNECT BY LEVEL <= 1500")
        .await;
    scratch.run("COMMIT").await;

    // Act
    let data = scratch.session.table_rows(&table, "", ALL_ROWS).await;
    scratch.drop_all().await;

    // Assert
    assert_eq!(data.unwrap().rows.len(), 1500);
}
