---
title: Databases
description: SQLite, PostgreSQL, pools, row and schema deriving, query builders, repositories, changesets, and migrations in Mesh
---

# Databases

Use `Sqlite` for embedded, single-node storage. Use `Pg` for direct PostgreSQL connections and `Pool` for shared services. Both drivers accept parameterized SQL and report errors through `Result`. The `Query`, `Expr`, `Repo`, `Changeset`, and `Migration` modules target PostgreSQL pools.

Do not share a SQLite file across application nodes. Use PostgreSQL and see [Autonomous Clusters](/docs/autonomous-clusters/) for routing and continuity.

## SQLite

`Sqlite.open(":memory:")` creates an in-memory database; a filesystem path creates or opens a local database file.

```mesh
fn run() -> Int!String do
  let db = Sqlite.open(":memory:")?
  Sqlite.execute(
    db,
    "CREATE TABLE notes (id INTEGER PRIMARY KEY, body TEXT NOT NULL)",
    []
  )?
  Sqlite.execute(
    db,
    "INSERT INTO notes (id, body) VALUES (?, ?)",
    ["1", "hello"]
  )?

  let rows = Sqlite.query(db, "SELECT id, body FROM notes WHERE id = ?", ["1"])?
  println(Map.get(List.head(rows), "body"))
  Sqlite.close(db)
  Ok(0)
end
```

| Function | Returns | Description |
|----------|---------|-------------|
| `Sqlite.open(path)` | `Result<SqliteConn, String>` | Open a file or `:memory:` database |
| `Sqlite.close(connection)` | `Unit` | Close the connection |
| `Sqlite.execute(connection, sql, params)` | `Result<Int, String>` | Execute parameterized DDL or DML and return the affected-row count |
| `Sqlite.query(connection, sql, params)` | `Result<List<Map<String, String>>, String>` | Return rows keyed by column name |
| `Sqlite.begin(connection)` | `Result<Unit, String>` | Begin a transaction |
| `Sqlite.commit(connection)` | `Result<Unit, String>` | Commit the transaction |
| `Sqlite.rollback(connection)` | `Result<Unit, String>` | Roll back the transaction |

Use `?` placeholders. For row decoding, SQL `NULL`, parameter counts, and size limits, see [Struct Row Decoding](#struct-row-decoding) and [Binary and NULL Values](#binary-and-null-values).

## PostgreSQL Connections and Pools

The PostgreSQL compatibility matrix tests 18.7 and 19.0 over TCP with SCRAM-SHA-256 and verified TLS. It covers direct connections, pools, repository operations, migrations, and durable Jobs. PostgreSQL 17 also runs the durable Jobs proof.

Use `Pg.connect` for one connection or `Pool.open` for concurrent applications:

```mesh
fn main() do
  let url = Env.get("DATABASE_URL", "")
  case Pool.open(url, 1, 8, 5_000) do
    Ok(pool) -> do
      println("database ready")
      Pool.close(pool)
    end
    Err(error) -> IO.eprintln("database unavailable: #{error}")
  end
end
```

`Pool.open(url, min_size, max_size, checkout_timeout_ms)` opens the minimum connections eagerly and bounds concurrent checkouts at the maximum.

By default, every idle checkout runs a `SELECT 1` health check. Add `mesh_pool_hot_checkout=1` to a pool URL to skip the check for connections returned less than 500 ms ago. The option applies only to that pool.

A silently failed connection may delay a statement until the socket fails. The driver sends each write once. If the server committed before its reply was lost, reconcile the write using an application request key before retrying.

Use `postgres://user:password@host:port/database` with bracketed IPv6 hosts such as `[::1]`. Set `sslmode` in the URL query:

- `require`, `verify-ca`, and `verify-full` require TLS.
- `prefer` (default) and `allow` use TLS when offered.
- `disable` never uses TLS. Other values are errors.

Mesh always verifies TLS certificates and hostnames as libpq's `verify-full` does. For a private CA, specify its PEM file, for example `?sslmode=verify-full&sslrootcert=/etc/ssl/db-ca.pem`.

Authentication supports SCRAM-SHA-256, md5, and cleartext passwords. The server has 30 seconds to answer the connection handshake. Use PostgreSQL's `statement_timeout` to bound subsequent statements.

### Direct PostgreSQL API

| Function | Returns | Description |
|----------|---------|-------------|
| `Pg.connect(url)` | `Result<PgConn, String>` | Open one PostgreSQL connection |
| `Pg.close(connection)` | `Unit` | Consume and close it |
| `Pg.execute(connection, sql, params)` | `Result<Int, String>` | Borrow it to execute parameterized SQL |
| `Pg.query(connection, sql, params)` | `Result<List<Map<String, String>>, String>` | Borrow it to query rows as string maps |
| `Pg.query_as(connection, sql, params, decoder)` | `Result<List<Result<T, String>>, String>` | Decode every returned row |
| `Pg.begin(connection)` | `Result<Unit, String>` | Begin a transaction |
| `Pg.commit(connection)` | `Result<Unit, String>` | Commit; an error if a failed statement aborted the transaction, which PostgreSQL then rolls back |
| `Pg.rollback(connection)` | `Result<Unit, String>` | Roll back |
| `Pg.transaction(connection, fn)` | `Result<Unit, String>` | Borrow it for a callback whose `PgConn` parameter is also declared `borrow` |

`PgConn` is affine. Assignments and ordinary parameters move it, database operations borrow it, and `Pg.close` consumes it. It cannot cross actor boundaries. Use `$1`, `$2`, and so on for PostgreSQL placeholders.

`Pg.transaction` commits on `Ok` and rolls back on `Err` or panic. A failed statement aborts the transaction even if the callback ignores the error, so commit fails.

### Pool API

| Function | Returns | Description |
|----------|---------|-------------|
| `Pool.open(url, min, max, timeout_ms)` | `Result<PoolHandle, String>` | Create a bounded PostgreSQL pool |
| `Pool.close(pool)` | `Unit` | Close all pooled connections |
| `Pool.execute(pool, sql, params)` | `Result<Int, String>` | Execute using a checked-out connection |
| `Pool.query(pool, sql, params)` | `Result<List<Map<String, String>>, String>` | Query using a checked-out connection |
| `Pool.query_as(pool, sql, params, decoder)` | `Result<List<Result<T, String>>, String>` | Query and decode each row |

Pool leases are internal to the runtime. Use scoped pool operations, [typed value variants](#binary-and-null-values), or `Repo`.

## Binary and NULL Values

The string APIs bind text and return string columns, with SQL `NULL` represented as `""`. To preserve bytes and distinguish NULL from empty values, use the `_values` APIs with `DbValue` (`Text(String)`, `Binary(Bytes)`, or `Null`):

```mesh
fn save_avatar(db :: SqliteConn, user_id :: String, image :: Bytes) -> Int!String do
  Sqlite.execute_values(
    db,
    "INSERT INTO avatars (user_id, image, caption) VALUES (?, ?, ?)",
    [Text(user_id), Binary(image), Null]
  )
end

fn load_avatar(db :: SqliteConn, user_id :: String) -> Bytes!String do
  let rows = Sqlite.query_values(
    db,
    "SELECT image FROM avatars WHERE user_id = ?",
    [Text(user_id)]
  )?
  case rows do
    [] -> Err("no avatar")
    row :: _ -> case Map.get(row, "image") do
      Binary(image) -> Ok(image)
      _ -> Err("image is not a BLOB")
    end
  end
end
```

| Function | Returns | Description |
|----------|---------|-------------|
| `Sqlite.execute_values(connection, sql, params)` | `Result<Int, String>` | Execute with `DbValue` parameters and return the affected-row count |
| `Sqlite.query_values(connection, sql, params)` | `Result<List<Map<String, DbValue>>, String>` | Query rows as `DbValue` maps |
| `Pg.execute_values(connection, sql, params)` | `Result<Int, String>` | Borrow the connection to execute with `DbValue` parameters |
| `Pg.query_values(connection, sql, params)` | `Result<List<Map<String, DbValue>>, String>` | Borrow the connection to query rows as `DbValue` maps |
| `Pool.execute_values(pool, sql, params)` | `Result<Int, String>` | Execute using a checked-out connection |
| `Pool.query_values(pool, sql, params)` | `Result<List<Map<String, DbValue>>, String>` | Query using a checked-out connection |

`Binary` binds a SQLite BLOB or a PostgreSQL binary-format value such as `bytea`. `Null` binds SQL `NULL`, distinct from an empty `Binary`. Results use `Null` for SQL `NULL`, `Binary` for BLOB and `bytea`, and `Text` for all other columns in database text form (for example `Text("1")`). PostgreSQL rejects invalid UTF-8 in text. SQLite replaces it.

All query APIs limit values to 16 MiB and results to 100,000 rows and 64 MiB. Statements accept up to 32,766 SQLite or 32,767 PostgreSQL parameters. SQLite requires one parameter per placeholder.

## Struct Row Decoding

`deriving(Row)` generates `Type.from_row(Map<String, String>) -> Result<Type, String>`. It validates required columns and converts `String`, `Int`, `Float`, `Bool`, and optional forms.

```mesh
struct User do
  id :: String
  name :: String
  age :: Int
  bio :: Option<String>
end deriving(Row)

let decoded = Pool.query_as(
  pool,
  "SELECT id, name, age, bio FROM users ORDER BY name",
  [],
  User.from_row
)
```

`Pg.query_as` and `Pool.query_as` return an outer `Result` for query failure and an inner `Result` per row for decoding failure. SQLite has no `query_as`. Decode `Sqlite.query` rows manually or use `List.map(rows, User.from_row)`.

## Schema Metadata

`deriving(Schema)` creates database metadata from a struct. It can be combined with `Row`:

```mesh
struct User do
  table "people"
  primary_key :uuid
  timestamps true

  uuid :: String
  name :: String
  has_many :posts, Post
end deriving(Schema, Row)

struct Post do
  id :: String
  user_id :: String
  title :: String
  belongs_to :user, User
end deriving(Schema, Row)
```

| Generated member | Description |
|------------------|-------------|
| `User.__table__()` | Configured table, or the lowercased plural struct name |
| `User.__primary_key__()` | Configured key, or `"id"` |
| `User.__fields__()` | Field-name list; timestamps add `inserted_at` and `updated_at` |
| `User.__field_types__()` | `field:SQL_TYPE` metadata |
| `User.__relationships__()` | Compact `belongs_to`, `has_one`, and `has_many` relationship metadata |
| `User.__relationship_meta__()` | Foreign key, target table and referenced primary key (respecting schema settings), and declaring struct |
| `User.__name_col__()` | Per-field column-name accessor |

Schema metadata drives query construction and `Repo.preload`; it does not run migrations automatically.

## Query Builder

Build an immutable `Query` with pipes:

```mesh
let query = Query.from(User.__table__())
  |> Query.select(User.__fields__())
  |> Query.where(:active, "true")
  |> Query.where_op(:age, :gte, "18")
  |> Query.order_by(:name, :asc)
  |> Query.limit(50)
```

### Filtering

| Function | Description |
|----------|-------------|
| `Query.from(table)` | Start a query |
| `Query.where(query, field, value)` | Equality predicate |
| `Query.where_op(query, field, operator, value)` | Predicate using `:eq`, `:neq`, `:lt`, `:lte`, `:gt`, `:gte`, `:like`, or `:ilike` (any other atom is a panic) |
| `Query.where_in(query, field, values)` | `IN` predicate (an empty list matches no row) |
| `Query.where_not_in(query, field, values)` | `NOT IN` predicate (an empty list matches every row) |
| `Query.where_between(query, field, low, high)` | Inclusive range predicate |
| `Query.where_null(query, field)` | `IS NULL` |
| `Query.where_not_null(query, field)` | `IS NOT NULL` |
| `Query.where_or(query, fields, values)` | Group parallel equality predicates with `OR`, each field equal to the value at its place (lists of different lengths are a panic; empty lists match no row) |
| `Query.where_expr(query, expression)` | Add a structured `Expr` predicate |
| `Query.where_sub(query, field, subquery)` | Add `field IN (subquery)`, the subquery built as `Repo.all` would run it, every clause included |

### Selection and Shape

| Function | Description |
|----------|-------------|
| `Query.select(query, fields)` | Select named columns; a name may be qualified, as `writers.handle` or `writers.*` |
| `Query.select_expr(query, expression)` | Select one structured expression |
| `Query.select_exprs(query, expressions)` | Select several structured expressions |
| `Query.select_count(query)` | Select `count(*)` |
| `Query.select_count_field(query, field)` | Count non-null field values |
| `Query.select_sum(query, field)` | Select a sum |
| `Query.select_avg(query, field)` | Select an average |
| `Query.select_min(query, field)` | Select a minimum |
| `Query.select_max(query, field)` | Select a maximum |
| `Query.order_by(query, field, direction)` | Order with `:asc` or `:desc` (any other atom is a panic) |
| `Query.limit(query, count)` | Bound returned rows |
| `Query.offset(query, count)` | Skip rows |
| `Query.join(query, kind, table, on_clause)` | Add an `:inner`, `:left`, or `:right` join (any other atom is a panic) |
| `Query.join_as(query, kind, table, alias, on_clause)` | Add an aliased join of the same kinds |
| `Query.group_by(query, field)` | Group on a field |
| `Query.having(query, clause, value)` | Add a parameterized aggregate predicate |

### Explicit SQL Fragments

| Function | Description |
|----------|-------------|
| `Query.fragment(query, sql, params)` | Append a parameterized fragment |
| `Query.select_raw(query, expressions)` | Select raw SQL expressions |
| `Query.where_raw(query, sql, params)` | Add a raw parameterized predicate |
| `Query.order_by_raw(query, sql)` | Add a raw order expression |
| `Query.group_by_raw(query, sql)` | Add a raw grouping expression |

Use structured builders where possible. In fragments, `?` binds the next parameter and `$N` the Nth. Quoted text and identifiers treat `?` literally. `Query.fragment` and `Query.where_raw` panic unless the parameter count matches the number of `?` placeholders or the highest `$N`.

## Structured SQL Expressions

`Expr.value` binds a parameter rather than interpolating it into SQL. `Expr.column` references an identifier.

| Functions | Purpose |
|-----------|---------|
| `Expr.column`, `Expr.value`, `Expr.null` | Columns, parameters, and SQL `NULL` |
| `Expr.call`, `Expr.fn_call` | Function calls with expression arguments |
| `Expr.add`, `Expr.sub`, `Expr.mul`, `Expr.div` | Arithmetic |
| `Expr.eq`, `Expr.neq`, `Expr.lt`, `Expr.lte`, `Expr.gt`, `Expr.gte` | Comparisons |
| `Expr.case`, `Expr.case_when` | Paired conditions/results plus an else expression (lists of different lengths are a panic) |
| `Expr.coalesce` | First non-null expression |
| `Expr.excluded` | Refer to an upsert's `EXCLUDED` value (beside it, `Expr.column` names the existing row's) |
| `Expr.label` | Assign a selected expression's output name |

`Expr.alias` remains available as a compatibility synonym; use `Expr.label` in new code.

```mesh
let query = Query.from("accounts")
  |> Query.select_exprs([
    Expr.label(
      Expr.coalesce([Expr.column("nickname"), Expr.value("anonymous")]),
      "display_name"
    ),
    Expr.label(Expr.add(Expr.column("balance"), Expr.value("10")), "next_balance")
  ])
```

## Repository Operations

`Repo` runs queries against a `PoolHandle`. Operations return `Result` with rows as `Map<String, String>` or lists of maps, counts as `Int`, and errors as strings (or a `Changeset` for changeset writes).

### Reads

| Function | Description |
|----------|-------------|
| `Repo.all(pool, query)` | Return all rows |
| `Repo.one(pool, query)` | Return the first row, or `Err("not found")` |
| `Repo.get(pool, table, id)` | Read by primary-key value (the table's primary key column, or `id` when it has no single-column one) |
| `Repo.get_by(pool, table, field, value)` | Read by one field |
| `Repo.count(pool, query)` | Count the rows the query returns (with `group_by`, its groups): `Result<Int, String>` |
| `Repo.exists(pool, query)` | Test whether the query returns a row: `Result<Bool, String>` |
| `Repo.preload(pool, rows, associations, relationship_meta)` | Load associations, returning `Result<List<Map<String, String>>, String>` |

For `Repo.preload`, pass association names as `List<String>` (for example `"posts.comments"`, which also loads posts). Pass the rows' struct relationship metadata first, then each struct along the nested path in order. Each row stores the association's JSON text under its name: an array for `has_many`, or a row or `null` for `has_one` and `belongs_to`. Nested associations appear inside those values. Decode with `Json.parse` or a `deriving(Json)` type's `from_json`.

### Writes

| Function | Description |
|----------|-------------|
| `Repo.insert(pool, table, fields)` | Insert string-valued fields and return the row |
| `Repo.insert_expr(pool, table, fields)` | Insert expression-valued fields |
| `Repo.update(pool, table, id, fields)` | Update by primary key (as `Repo.get` finds it) from a `Map<String, String>`; returns the updated row |
| `Repo.update_where(pool, table, fields, query)` | Update matching rows with string values |
| `Repo.update_where_expr(pool, table, fields, query)` | Update matching rows with expressions |
| `Repo.delete(pool, table, id)` | Delete by primary key (as `Repo.get` finds it) and return the row |
| `Repo.delete_where(pool, table, query)` | Delete matching rows and return a count |
| `Repo.delete_where_returning(pool, table, query)` | Delete and return rows |
| `Repo.insert_or_update(pool, table, fields, conflict_fields, update_fields)` | Upsert string-valued fields |
| `Repo.insert_or_update_expr(pool, table, fields, conflict_fields, updates)` | Upsert with expression updates |
| `Repo.insert_changeset(pool, table, changeset)` | Insert a valid changeset |
| `Repo.update_changeset(pool, table, id, changeset)` | Update from a valid changeset |
| `Repo.transaction(pool, fn)` | Run `fn(connection :: borrow PgConn)` and commit `Ok` or roll back `Err` |

The `_where` writes reject queries without conditions to prevent whole-table updates or deletes.

Expression writes make updates such as counters and server-side timestamps atomic:

```mesh
let query = Query.from("counters") |> Query.where(:id, "primary")
Repo.update_where_expr(
  pool,
  "counters",
  %{
    "value" => Expr.add(Expr.column("value"), Expr.value("1")),
    "touched_at" => Expr.fn_call("now", [])
  },
  query
)
```

`Repo.transaction` always returns the connection to the pool. Like `Pg.transaction`, the callback takes a `borrow PgConn` parameter and returns a `Result`. The transaction rolls back on `Err` or panic.

### Raw Repository Escape Hatches

| Function | Description |
|----------|-------------|
| `Repo.query_raw(pool, sql, params)` | Return rows from parameterized SQL |
| `Repo.execute_raw(pool, sql, params)` | Execute parameterized SQL and return affected rows |

## Changesets

A `Changeset` accepts only allowed fields, converts values, and collects validation errors before a repository write.

```mesh
let changeset = Changeset.cast(%{}, params, [:name, :email])
  |> Changeset.validate_required([:name, :email])
  |> Changeset.validate_length(:name, 2, 80)
  |> Changeset.validate_format(:email, "@")

if Changeset.valid(changeset) do
  Repo.insert_changeset(pool, "users", changeset)
else
  println(Json.encode(Changeset.errors(changeset)))
end
```

| Function | Description |
|----------|-------------|
| `Changeset.cast(data, params, allowed)` | Keep only allowed fields |
| `Changeset.cast_with_types(data, params, allowed, field_types)` | Cast values using schema field metadata |
| `Changeset.validate_required(changeset, fields)` | Require non-empty values |
| `Changeset.validate_length(changeset, field, min, max)` | Validate string length in characters; `-1` disables a bound |
| `Changeset.validate_format(changeset, field, substring)` | Require a string to contain the supplied substring |
| `Changeset.validate_inclusion(changeset, field, allowed)` | Require one of the supplied strings |
| `Changeset.validate_number(changeset, field, gt, lt, gte, lte)` | Validate integer bounds; `-1` disables a bound |
| `Changeset.valid(changeset)` | Return whether validation succeeded |
| `Changeset.errors(changeset)` | Return `Map<String, String>` errors |
| `Changeset.changes(changeset)` | Return accepted values |
| `Changeset.get_change(changeset, field)` | Read one accepted value, or `""` when absent |
| `Changeset.get_error(changeset, field)` | Read one error, or `""` when absent |

`Repo.insert_changeset` and `Repo.update_changeset` return `Result<Map<String, String>, Changeset>`. Invalid changesets or changesets with no changes return `Err(changeset)` without executing SQL. The latter get the `_base` error `"has no changes"`. PostgreSQL unique, foreign-key, and not-null violations become field errors. Other database failures become `_base` errors.

## Migrations

The `Migration` module runs PostgreSQL DDL through a pool.

| Function | Description |
|----------|-------------|
| `Migration.create_table(pool, table, columns)` | Create a table if absent |
| `Migration.drop_table(pool, table)` | Drop a table if present |
| `Migration.add_column(pool, table, definition)` | Add a column if absent |
| `Migration.drop_column(pool, table, column)` | Drop a column if present |
| `Migration.rename_column(pool, table, old, new)` | Rename a column |
| `Migration.create_index(pool, table, columns, options)` | Create a normal, unique, ordered, or partial index |
| `Migration.drop_index(pool, table, columns)` | Drop the index `create_index` made on the same columns (by its derived name) |
| `Migration.execute(pool, sql)` | Execute raw DDL |

As in `Query` and `Repo`, table names may be schema-qualified (`audit.events`). Indexes use the table's schema and the derived name `idx_<table>_<columns>` (unqualified table name).

Column definitions use `name:TYPE` or `name:TYPE:CONSTRAINTS`, such as `id:UUID:PRIMARY KEY`. Definitions without colons are literal SQL (such as table constraints). Index columns may end in `:ASC` or `:DESC`. Options accept `unique:true`, `name:index_name`, and a final `where:predicate`.

Use `meshc migrate generate <name>` to create a timestamped file exporting `up(pool)` and `down(pool)`. `meshc migrate up`, `meshc migrate down`, and `meshc migrate status` read `DATABASE_URL` and track applied versions in PostgreSQL. Migration names may contain lowercase ASCII letters, digits, and underscores.

## PostgreSQL-Specific Helpers

PostgreSQL expression helpers:

| Functions | Purpose |
|-----------|---------|
| `Pg.cast(expression, type)` | Explicit PostgreSQL cast |
| `Pg.jsonb`, `Pg.int`, `Pg.text`, `Pg.uuid`, `Pg.timestamptz` | Common typed casts |
| `Pg.gen_salt`, `Pg.crypt` | `pgcrypto` password expressions |
| `Pg.to_tsvector`, `Pg.plainto_tsquery`, `Pg.ts_rank`, `Pg.tsvector_matches` | Full-text search |
| `Pg.jsonb_contains` | JSONB containment |

PostgreSQL schema helpers operate on a pool, in its current schema (a table name here is one identifier):

| Function | Description |
|----------|-------------|
| `Pg.create_extension(pool, name)` | Install an extension if absent |
| `Pg.create_range_partitioned_table(pool, table, columns, partition_key)` | Create a range-partitioned table |
| `Pg.create_gin_index(pool, table, name, column, opclass)` | Create a GIN index |
| `Pg.create_daily_partitions_ahead(pool, table, days)` | Ensure upcoming daily partitions |
| `Pg.list_daily_partitions_before(pool, table, days)` | List old daily partitions |
| `Pg.drop_partition(pool, partition)` | Drop a named partition |

## Low-Level SQL Builders

`Orm` returns quoted PostgreSQL SQL strings with numbered placeholders.

| Function | Description |
|----------|-------------|
| `Orm.build_select(table, columns, where_clauses, order_by, limit, offset)` | Build `SELECT`; empty columns means `*`, and `-1` disables limit or offset |
| `Orm.build_insert(table, columns, returning)` | Build `INSERT` with one placeholder per column |
| `Orm.build_update(table, set_columns, where_clauses, returning)` | Build `UPDATE`; WHERE placeholders follow SET placeholders |
| `Orm.build_delete(table, where_clauses, returning)` | Build `DELETE` |

WHERE entries use forms such as `"name ="`, `"age >"`, or `"deleted_at IS NULL"`. Order entries use forms such as `"name ASC"`. Use trusted schema fragments, not request text. Prefer `Query` and `Repo` unless you need generated SQL strings.

## What's Next?

- [Autonomous Clusters](/docs/autonomous-clusters/) — shared PostgreSQL topology, routing, scaling, and continuity
- [Web](/docs/web/) — use pools and repositories from HTTP handlers
- [Type System](/docs/type-system/) — structs, `Result`, and deriving
