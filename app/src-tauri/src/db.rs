//! Local SQLite store. Unlike the old backend — which held scraped items in a
//! module-global dict that died with the process — items are persisted here, so
//! the app paints instantly on launch and keeps working offline.

use anyhow::Result;
use chrono::{DateTime, TimeZone, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::{HashMap, HashSet};

use crate::models::{DetailStatus, Item, ItemType, JobDetail};

const SCHEMA_VERSION: i32 = 9;

/// The setting that says the reader has been through the setup form, and so
/// that scraping may begin. Written by `migrate` for a store that already
/// existed — those readers were scraped before the form was asked — and by
/// `complete_onboarding` for everyone else. Lives here because the migration
/// is the one place that can tell an upgrade from a first launch.
pub const ONBOARDED_KEY: &str = "onboarded_at";

pub fn open(path: &std::path::Path) -> Result<Connection> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let conn = Connection::open(path)?;
    // WAL keeps a background refresh from blocking reads by the UI.
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    // NORMAL is the documented companion to WAL: durability is still crash-safe,
    // only a power cut can lose the last commit, and this is a rebuildable
    // cache of scraped listings. FULL costs an fsync per statement, which a
    // refresh writing 18,000 upserts pays 18,000 times.
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    // ~32 MB of page cache and no temp files on disk. The whole database is
    // 43 MB, so this is the difference between a read walking the file and a
    // read walking memory. `mmap_size` is advisory — SQLite silently ignores
    // it where mmap is unavailable, which is why it is not an error here.
    conn.pragma_update(None, "cache_size", -32_000)?;
    conn.pragma_update(None, "temp_store", "MEMORY")?;
    let _ = conn.pragma_update(None, "mmap_size", 268_435_456i64);
    // A WAL is only ever as small as the last checkpoint left it, and SQLite's
    // default is to reset it in place rather than shorten the file — so it
    // settles at the high-water mark of the largest write burst and stays
    // there. That burst is a refresh: 13,000 upserts and the enrichment pass
    // behind them, which had left a 14 MB journal sitting next to a database
    // nothing was writing to. The limit is what makes a checkpoint truncate
    // instead, so the space comes back between refreshes. It is a ceiling on
    // the file at rest, not a cap on the transaction — a bigger write still
    // grows the WAL and is simply cut back down afterwards.
    conn.pragma_update(None, "journal_size_limit", 4_194_304i64)?;
    migrate(&conn)?;
    enable_incremental_vacuum(&conn);
    // After the vacuum: building the index on a file that is about to be
    // rewritten would only be work done twice. Non-fatal, like the vacuum —
    // search over descriptions is a nicety, and a store that cannot build it
    // must still open.
    if let Err(e) = ensure_text_index(&conn) {
        log::warn!("could not build the description search index: {e}");
    }
    ensure_application_columns(&conn)?;
    // After the columns: its backfill reads them.
    ensure_application_history(&conn)?;
    ensure_pasted_postings(&conn)?;
    Ok(conn)
}

/// Job descriptions the reader pasted in to tailor a résumé against — a
/// posting found somewhere this app does not scrape.
///
/// Durable, and outside `migrate` like the tracker's columns: it is the
/// reader's own text, not a cached listing, so a schema bump must not drop it
/// and `clear_data` leaves it alone. A row is never edited — the skill memo is
/// keyed by URL, so pasting a corrected description is a new posting.
pub fn ensure_pasted_postings(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS pasted_postings (
            id         TEXT PRIMARY KEY,
            title      TEXT NOT NULL,
            company    TEXT,
            text       TEXT NOT NULL,
            created_at TEXT NOT NULL
        );",
    )?;
    Ok(())
}

/// One pasted job description.
#[derive(serde::Serialize, Debug, Clone, PartialEq)]
pub struct PastedPosting {
    pub id: String,
    pub title: String,
    pub company: Option<String>,
    pub text: String,
    pub created_at: String,
}

pub fn save_pasted(conn: &Connection, posting: &PastedPosting) -> Result<()> {
    conn.execute(
        "INSERT INTO pasted_postings (id, title, company, text, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            posting.id,
            posting.title,
            posting.company,
            posting.text,
            posting.created_at
        ],
    )?;
    Ok(())
}

fn pasted_of(row: &rusqlite::Row<'_>) -> rusqlite::Result<PastedPosting> {
    Ok(PastedPosting {
        id: row.get(0)?,
        title: row.get(1)?,
        company: row.get(2)?,
        text: row.get(3)?,
        created_at: row.get(4)?,
    })
}

pub fn load_pasted(conn: &Connection, id: &str) -> Result<Option<PastedPosting>> {
    Ok(conn
        .query_row(
            "SELECT id, title, company, text, created_at FROM pasted_postings WHERE id = ?1",
            params![id],
            pasted_of,
        )
        .optional()?)
}

/// Newest first.
pub fn list_pasted(conn: &Connection) -> Result<Vec<PastedPosting>> {
    let mut stmt = conn.prepare(
        "SELECT id, title, company, text, created_at FROM pasted_postings
         ORDER BY created_at DESC",
    )?;
    let rows = stmt.query_map([], pasted_of)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Deletes a pasted posting and every tailoring made against it, which has
/// nothing left to tailor to.
pub fn delete_pasted(conn: &Connection, id: &str, url: &str) -> Result<()> {
    conn.execute("DELETE FROM pasted_postings WHERE id = ?1", params![id])?;
    conn.execute("DELETE FROM resume_variants WHERE url = ?1", params![url])?;
    Ok(())
}

/// The application tracker's columns on `item_state`.
///
/// Added in place, outside `migrate`'s version gate, for the reason the text
/// index is: a version bump drops the items cache and costs a full re-scrape,
/// and three nullable columns are not worth that. `item_state` is durable, so
/// `ALTER TABLE … ADD COLUMN` is the only way to touch it anyway.
pub fn ensure_application_columns(conn: &Connection) -> Result<()> {
    for column in ["app_status", "app_updated_at", "app_note"] {
        add_column_if_missing(conn, "item_state", column, "TEXT")?;
    }
    Ok(())
}

/// Where an application stands, in the order an application moves through
/// them. Stored as the lowercase word; `lib/applications.ts` names the same
/// ones, with their labels and which of them are still in play.
///
/// `applied`, `interviewing`, `offer` and `rejected` are the tracker's
/// original set and must stay valid: they are what existing stores hold.
/// `interviewing` now sits between a scheduled interview and a finished one —
/// between rounds — which is what it always meant.
pub const APPLICATION_STATUSES: [&str; 10] = [
    "applied",
    "screening",
    "interview_scheduled",
    "interviewing",
    "interviewed",
    "offer",
    "accepted",
    "rejected",
    "withdrawn",
    "ghosted",
];

/// What the reader has done about one saved role.
#[derive(serde::Serialize, Debug, Clone, PartialEq)]
pub struct Application {
    pub url: String,
    /// One of [`APPLICATION_STATUSES`], or `None` for "saved, not applied yet".
    pub status: Option<String>,
    pub updated_at: Option<String>,
    pub note: Option<String>,
    /// Every change of status, oldest first. The last one is `status`, as of
    /// `updated_at`.
    pub history: Vec<ApplicationEvent>,
}

/// One change of status, and the moment it was made.
#[derive(serde::Serialize, Debug, Clone, PartialEq)]
pub struct ApplicationEvent {
    /// What an Undo names, so it takes back this change and no other.
    pub id: i64,
    /// The status it moved to; `None` when it went back to "not applied".
    pub status: Option<String>,
    pub at: String,
    /// Written by the backfill for an application tracked before there was a
    /// history: its date is real, but whatever came before it was never
    /// recorded.
    pub backfilled: bool,
}

/// The log of every status change an application has been through.
///
/// Durable — it is the reader's own record, not a cached listing — so it is
/// created here rather than in `migrate`, survives a schema bump, and is left
/// alone by `clear_data`. Not a foreign key to `item_state`, for the reason
/// `item_state` is not one to `items`: the row it describes can be cleared or
/// pruned, and the record has to outlive it (see [`restore_application`]).
///
/// The backfill gives every application tracked before this table existed
/// the one step that can honestly be said about it: its current status, on
/// the date it was set. `NOT EXISTS` makes it a no-op on every launch after
/// the first, and from then on every change writes a row, so a tracked
/// status with no history cannot arise again.
pub fn ensure_application_history(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS application_history (
            id         INTEGER PRIMARY KEY AUTOINCREMENT,
            url        TEXT NOT NULL,
            status     TEXT,
            at         TEXT NOT NULL,
            backfilled INTEGER NOT NULL DEFAULT 0
        );
        CREATE INDEX IF NOT EXISTS idx_app_history_url ON application_history (url, at);",
    )?;
    conn.execute(
        "INSERT INTO application_history (url, status, at, backfilled)
         SELECT url, app_status, COALESCE(app_updated_at, saved_at, ?1), 1
           FROM item_state s
          WHERE app_status IS NOT NULL
            AND NOT EXISTS (SELECT 1 FROM application_history h WHERE h.url = s.url)",
        params![Utc::now().to_rfc3339()],
    )?;
    Ok(())
}

/// Records an application's status and note. Only for a saved role: the
/// tracker lives on the Saved page, and a row nobody saved would be pruned
/// with the cache (see [`prune_orphan_states`]).
///
/// A change of status is also written to `application_history`, stamped with
/// the same instant as `app_updated_at`, and returned so the caller can offer
/// to undo exactly that change. Editing only the note records nothing.
///
/// Un-saving leaves these columns alone, so an Undo puts the status back.
pub fn set_application(
    conn: &Connection,
    url: &str,
    status: Option<&str>,
    note: Option<&str>,
) -> Result<Option<ApplicationEvent>> {
    if let Some(s) = status {
        anyhow::ensure!(
            APPLICATION_STATUSES.contains(&s),
            "unknown application status {s:?}"
        );
    }
    let note = note.map(str::trim).filter(|n| !n.is_empty());
    let tx = conn.unchecked_transaction()?;
    let current: Option<Option<String>> = tx
        .query_row(
            "SELECT app_status FROM item_state WHERE url = ?1 AND saved_at IS NOT NULL",
            params![url],
            |r| r.get(0),
        )
        .optional()?;
    let Some(current) = current else {
        anyhow::bail!("only a saved role can be tracked");
    };
    let now = Utc::now().to_rfc3339();
    tx.execute(
        "UPDATE item_state
            SET app_status = ?2, app_note = ?3,
                app_updated_at = CASE WHEN app_status IS ?2 THEN app_updated_at ELSE ?4 END
          WHERE url = ?1",
        params![url, status, note, now],
    )?;
    let event = if current.as_deref() == status {
        None
    } else {
        tx.execute(
            "INSERT INTO application_history (url, status, at) VALUES (?1, ?2, ?3)",
            params![url, status, now],
        )?;
        Some(ApplicationEvent {
            id: tx.last_insert_rowid(),
            status: status.map(str::to_string),
            at: now,
            backfilled: false,
        })
    };
    tx.commit()?;
    Ok(event)
}

/// Takes back one recorded change: deletes its history row and sets the
/// status to whatever the history now ends on — the step before it, or "not
/// applied" when it was the first. Taking back a change that is no longer
/// the latest only removes it from the record; the current status was set by
/// a later change and stands.
///
/// Works on an un-saved row too, so an Undo still lands if the role was
/// un-starred in between. The note is the reader's text and is left alone.
pub fn undo_application_change(conn: &Connection, url: &str, id: i64) -> Result<()> {
    let tx = conn.unchecked_transaction()?;
    let removed = tx.execute(
        "DELETE FROM application_history WHERE id = ?1 AND url = ?2",
        params![id, url],
    )?;
    anyhow::ensure!(removed == 1, "that change is no longer on record");
    let latest = latest_event(&tx, url)?;
    tx.execute(
        "UPDATE item_state SET app_status = ?2, app_updated_at = ?3 WHERE url = ?1",
        params![
            url,
            latest.as_ref().and_then(|(s, _)| s.as_deref()),
            latest.as_ref().map(|(_, at)| at.as_str()),
        ],
    )?;
    tx.commit()?;
    Ok(())
}

/// The status and instant a role's history ends on.
fn latest_event(conn: &Connection, url: &str) -> Result<Option<(Option<String>, String)>> {
    Ok(conn
        .query_row(
            "SELECT status, at FROM application_history WHERE url = ?1
              ORDER BY at DESC, id DESC LIMIT 1",
            params![url],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

/// Puts a role's status back from its history when its state row has never
/// been tracked as far as `item_state` knows — which is what `clear_data`
/// and [`prune_orphan_states`] leave behind, while the history survives. Run
/// on save, so starring the role again shows where the application stood
/// rather than a timeline that disagrees with its own status. A status set
/// back to "not applied" has an `app_updated_at`, and is left alone.
fn restore_application(conn: &Connection, url: &str) -> Result<()> {
    let tracked: Option<bool> = conn
        .query_row(
            "SELECT app_status IS NOT NULL OR app_updated_at IS NOT NULL
               FROM item_state WHERE url = ?1",
            params![url],
            |r| r.get(0),
        )
        .optional()?;
    if tracked != Some(false) {
        return Ok(());
    }
    if let Some((status, at)) = latest_event(conn, url)? {
        conn.execute(
            "UPDATE item_state SET app_status = ?2, app_updated_at = ?3 WHERE url = ?1",
            params![url, status, at],
        )?;
    }
    Ok(())
}

/// Every saved role's application state, for the ones that have any: a
/// status, a note, or a history (a role set back to "not applied" still has
/// a record worth showing).
pub fn load_applications(conn: &Connection) -> Result<Vec<Application>> {
    let mut history: HashMap<String, Vec<ApplicationEvent>> = HashMap::new();
    let mut stmt = conn.prepare(
        "SELECT h.url, h.id, h.status, h.at, h.backfilled
           FROM application_history h
           JOIN item_state s ON s.url = h.url
          WHERE s.saved_at IS NOT NULL
          ORDER BY h.url, h.at, h.id",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            ApplicationEvent {
                id: row.get(1)?,
                status: row.get(2)?,
                at: row.get(3)?,
                backfilled: row.get(4)?,
            },
        ))
    })?;
    for row in rows {
        let (url, event) = row?;
        history.entry(url).or_default().push(event);
    }

    let mut stmt = conn.prepare(
        "SELECT url, app_status, app_updated_at, app_note FROM item_state
          WHERE saved_at IS NOT NULL",
    )?;
    let rows = stmt
        .query_map([], |row| {
            Ok(Application {
                url: row.get(0)?,
                status: row.get(1)?,
                updated_at: row.get(2)?,
                note: row.get(3)?,
                history: Vec::new(),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows
        .into_iter()
        .filter_map(|mut app| {
            app.history = history.remove(&app.url).unwrap_or_default();
            let any = app.status.is_some() || app.note.is_some() || !app.history.is_empty();
            any.then_some(app)
        })
        .collect())
}

/// One saved role's application state, to hand back after a change to it.
pub fn load_application(conn: &Connection, url: &str) -> Result<Option<Application>> {
    Ok(load_applications(conn)?.into_iter().find(|a| a.url == url))
}

/// The full-text index over fetched postings, built once and then kept in
/// step with `job_details` by triggers.
///
/// List rows never carry a description (that is what keeps the Roles payload
/// small), so without this a word that only appears in the body — "visa
/// sponsorship", "relocation", "on-call" — could not be searched for at all.
///
/// Measured against a real store: 6.9 MB of index for 25.7 MB of text, built
/// in under a second, and a term lookup in well under a millisecond. It is
/// contentless — the text already lives in `job_details`, and keeping a second
/// copy would cost the full 25 MB again — with `detail=column`, which drops
/// phrase positions (a quoted phrase is still checked by the UI over the row
/// it has) for an index a third the size.
///
/// Created outside `migrate` and its version gate on purpose: a schema bump
/// drops the whole items cache, and nothing here is worth a full re-scrape.
/// Everything is `IF NOT EXISTS`, so this is a no-op on every launch after
/// the first. The rowid map is an `INTEGER PRIMARY KEY` because the plain
/// rowid of `job_details` (a TEXT-keyed table) may be renumbered by `VACUUM`,
/// which `clear_data` runs, and an index keyed on it would then point at the
/// wrong postings.
pub fn ensure_text_index(conn: &Connection) -> Result<()> {
    let existed: bool = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'job_text_ids'",
            [],
            |_| Ok(()),
        )
        .optional()?
        .is_some();

    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS job_text_ids (
            id  INTEGER PRIMARY KEY,
            url TEXT NOT NULL UNIQUE
        );

        CREATE VIRTUAL TABLE IF NOT EXISTS job_text USING fts5(
            body,
            content = '',
            contentless_delete = 1,
            tokenize = 'unicode61 remove_diacritics 2',
            detail = 'column'
        );

        -- An upsert that inserts fires this; one that conflicts fires the
        -- UPDATE trigger below. Delete-then-insert, so a row that somehow
        -- already had an entry is replaced rather than doubled.
        --
        -- `NOT EXISTS` rather than `INSERT OR IGNORE`: inside a trigger the
        -- outer statement's conflict policy wins over the trigger's own, so an
        -- upsert from `save_details` would turn the IGNORE back into ABORT.
        CREATE TRIGGER IF NOT EXISTS job_text_after_insert
        AFTER INSERT ON job_details WHEN new.status = 'ok' BEGIN
            INSERT INTO job_text_ids (url)
                SELECT new.url WHERE NOT EXISTS (SELECT 1 FROM job_text_ids WHERE url = new.url);
            DELETE FROM job_text WHERE rowid = (SELECT id FROM job_text_ids WHERE url = new.url);
            INSERT INTO job_text (rowid, body) VALUES (
                (SELECT id FROM job_text_ids WHERE url = new.url),
                concat_ws(' ', new.description, new.requirements, new.responsibilities, new.perks)
            );
        END;

        CREATE TRIGGER IF NOT EXISTS job_text_after_update
        AFTER UPDATE ON job_details BEGIN
            DELETE FROM job_text WHERE rowid = (SELECT id FROM job_text_ids WHERE url = old.url);
            DELETE FROM job_text_ids WHERE url = old.url AND new.status <> 'ok';
            INSERT INTO job_text_ids (url)
                SELECT new.url WHERE new.status = 'ok'
                   AND NOT EXISTS (SELECT 1 FROM job_text_ids WHERE url = new.url);
            INSERT INTO job_text (rowid, body)
                SELECT id, concat_ws(' ', new.description, new.requirements, new.responsibilities, new.perks)
                  FROM job_text_ids WHERE url = new.url AND new.status = 'ok';
        END;

        CREATE TRIGGER IF NOT EXISTS job_text_after_delete
        AFTER DELETE ON job_details BEGIN
            DELETE FROM job_text WHERE rowid = (SELECT id FROM job_text_ids WHERE url = old.url);
            DELETE FROM job_text_ids WHERE url = old.url;
        END;
        "#,
    )?;

    if !existed {
        // First launch with the index: read in what was fetched before it.
        let started = std::time::Instant::now();
        conn.execute_batch(
            r#"
            INSERT OR IGNORE INTO job_text_ids (url)
                SELECT url FROM job_details WHERE status = 'ok';
            INSERT INTO job_text (rowid, body)
                SELECT i.id, concat_ws(' ', d.description, d.requirements, d.responsibilities, d.perks)
                  FROM job_text_ids i JOIN job_details d ON d.url = i.url;
            "#,
        )?;
        let rows: i64 = conn.query_row("SELECT count(*) FROM job_text_ids", [], |r| r.get(0))?;
        log::info!(
            "built the description search index over {rows} postings in {} ms",
            started.elapsed().as_millis()
        );
    }
    Ok(())
}

/// A word the description index can be asked about: letters and digits only.
///
/// The tokenizer splits on everything else, so "c++" would be asked as "c" —
/// a prefix of half the vocabulary — and ".net" as "net". Those stay with the
/// UI's own matcher, which reads them as written.
pub fn indexable_term(term: &str) -> bool {
    (2..=40).contains(&term.chars().count()) && term.chars().all(|c| c.is_alphanumeric())
}

/// For each term, the postings whose fetched text has a word starting with it.
///
/// Per term rather than one combined match, because the UI ANDs the terms
/// across *all* of a posting's fields: "react toronto" should find a posting
/// whose body says React and whose location says Toronto, which no single
/// index holds both halves of. Terms the index cannot answer (see
/// [`indexable_term`]) are left out of the result.
pub fn search_details(conn: &Connection, terms: &[String]) -> Result<HashMap<String, Vec<String>>> {
    let mut stmt = conn.prepare_cached(
        "SELECT i.url FROM job_text t JOIN job_text_ids i ON i.id = t.rowid
          WHERE job_text MATCH ?1",
    )?;
    let mut out = HashMap::new();
    for term in terms {
        let term = term.to_lowercase();
        if !indexable_term(&term) || out.contains_key(&term) {
            continue;
        }
        // Quoted, so nothing in it is read as FTS syntax. `*` makes it a
        // prefix — but not for two letters: "ai" or "go" as a prefix is a
        // large slice of the vocabulary ("aid", "gone"), and the answer would
        // be most of the cache shipped as URLs on every keystroke. Two letters
        // match as a whole word.
        let query = if term.chars().count() < 3 {
            format!("\"{term}\"")
        } else {
            format!("\"{term}\"*")
        };
        let urls = stmt
            .query_map([&query], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        out.insert(term, urls);
    }
    Ok(out)
}

/// Puts the file into incremental auto-vacuum, converting one that predates
/// this if that is what it finds.
///
/// Deleting rows does not shrink a SQLite file. The pages go on a freelist and
/// are reused by later inserts, so a store that prunes at 60 days sits forever
/// at its own high-water mark: the cache had 8 MB of freed pages it was never
/// going to hand back. `INCREMENTAL` is the mode that lets
/// [`incremental_vacuum`] return them a bounded number at a time — as opposed
/// to `FULL`, which does it on every commit and would make each of those
/// 13,000 upserts pay for the privilege.
///
/// The mode is a property of the file, and changing it on a file that already
/// has one means rewriting the file, which is what the `VACUUM` is for. That
/// runs once, on the first launch after this shipped, and it is also the pass
/// that hands back whatever the freelist had accumulated until then.
///
/// Deliberately not fatal. A `VACUUM` writes a second copy of the database
/// before replacing the original, so the one machine where it cannot run is a
/// machine with no room left — which is exactly the machine that most needs
/// the app to still open. Failing here would turn a full disk into an app that
/// will not launch, to save space it can open without.
fn enable_incremental_vacuum(conn: &Connection) {
    let mode: i32 = match conn.pragma_query_value(None, "auto_vacuum", |r| r.get(0)) {
        Ok(mode) => mode,
        Err(e) => {
            log::warn!("could not read auto_vacuum: {e}");
            return;
        }
    };
    if mode == INCREMENTAL_AUTO_VACUUM {
        return;
    }
    if let Err(e) = conn
        .pragma_update(None, "auto_vacuum", "INCREMENTAL")
        .and_then(|()| conn.execute_batch("VACUUM"))
    {
        log::warn!("could not convert the store to incremental auto-vacuum: {e}");
    }
}

/// What `PRAGMA auto_vacuum` reads back as once the file is in incremental
/// mode. SQLite answers this pragma numerically whatever it was set with.
const INCREMENTAL_AUTO_VACUUM: i32 = 2;

/// Hands pages freed by a prune back to the filesystem.
///
/// Called after the prunes on the refresh path rather than on a timer: that is
/// the only moment rows leave in bulk, and a refresh is already the slow thing.
/// A no-op until [`enable_incremental_vacuum`] has run, and harmless when the
/// freelist is empty.
///
/// Stepped to exhaustion, and that is the whole subtlety. `PRAGMA
/// incremental_vacuum` is not a statement that does its work and returns — it
/// is a VDBE program that moves **one page per step**, and the argument-less
/// form means "keep going until the freelist is empty" only if the caller
/// keeps stepping. `execute_batch` steps once, so the obvious spelling of this
/// function reclaimed a single 4 KB page per refresh and looked like it
/// worked. `pruning_hands_the_pages_back_to_the_disk` is what catches that: it
/// asserts on the size of the file, which is the only thing that can tell the
/// difference.
pub fn incremental_vacuum(conn: &Connection) -> Result<()> {
    let mut stmt = conn.prepare("PRAGMA incremental_vacuum")?;
    let mut rows = stmt.query([])?;
    while rows.next()?.is_some() {}
    Ok(())
}

/// Rows in the item cache, without materialising them.
///
/// `feed_status` used to answer this by loading all 18,240 items and calling
/// `.len()`, which is 38 ms and several megabytes of allocation to produce one
/// integer — on a command the UI calls after every save and every dismissal.
pub fn count_items(conn: &Connection) -> Result<usize> {
    Ok(conn.query_row("SELECT COUNT(*) FROM items", [], |r| r.get::<_, i64>(0))? as usize)
}

/// How many cached items each source is currently contributing.
pub fn source_counts(conn: &Connection) -> Result<HashMap<String, usize>> {
    let mut stmt =
        conn.prepare("SELECT source_platform, COUNT(*) FROM items GROUP BY source_platform")?;
    let rows = stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)? as usize))
    })?;
    Ok(rows.flatten().collect())
}

/// Every distinct source in the cache, alphabetically.
pub fn distinct_sources(conn: &Connection) -> Result<Vec<String>> {
    let mut stmt =
        conn.prepare("SELECT DISTINCT source_platform FROM items ORDER BY source_platform")?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
    Ok(rows.flatten().collect())
}

/// How many items the user has starred and how many they have dismissed.
pub fn state_counts(conn: &Connection) -> Result<(usize, usize)> {
    Ok(conn.query_row(
        "SELECT COUNT(saved_at), COUNT(dismissed_at) FROM item_state",
        [],
        |r| Ok((r.get::<_, i64>(0)? as usize, r.get::<_, i64>(1)? as usize)),
    )?)
}

/// One posting's fetched description, for the detail pane.
///
/// The list commands deliberately do not carry this: `load_details` is 28 MB
/// of text across the cache, and a list renders none of it. The pane asks for
/// the one posting it is showing instead.
pub fn load_detail(conn: &Connection, url: &str) -> Result<Option<JobDetail>> {
    let mut stmt = conn.prepare(
        "SELECT description, requirements, responsibilities, perks,
                tagged_skills, status, closes_at, salary_min, salary_max,
                salary_currency, salary_period
         FROM job_details WHERE url = ?1",
    )?;
    Ok(stmt
        .query_row(params![url], |row| {
            let tagged: String = row.get(4)?;
            let status: String = row.get(5)?;
            Ok(JobDetail {
                description: row.get(0)?,
                requirements: row.get(1)?,
                responsibilities: row.get(2)?,
                perks: row.get(3)?,
                tagged_skills: serde_json::from_str(&tagged).unwrap_or_default(),
                closes_at: row
                    .get::<_, Option<String>>(6)?
                    .and_then(|s| parse_rfc3339(&s)),
                salary_min: row.get(7)?,
                salary_max: row.get(8)?,
                salary_currency: row.get(9)?,
                salary_period: row.get(10)?,
                status: DetailStatus::from_label(&status),
            })
        })
        .optional()?)
}

/// One cached item by URL, for the detail pane. `None` once the cache has
/// pruned it — the saved list keeps its own snapshot for exactly that case.
pub fn load_item(conn: &Connection, url: &str) -> Result<Option<Item>> {
    Ok(load_items_where(conn, "WHERE url = ?1", params![url])?
        .into_iter()
        .next())
}

fn migrate(conn: &Connection) -> Result<()> {
    let version: i32 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    if version >= SCHEMA_VERSION {
        return Ok(());
    }

    // `items` is a rebuildable cache, so schema changes just drop and refetch
    // rather than carrying migration logic. `settings`, `item_state` and
    // `job_details` hold the only data worth keeping and are never dropped —
    // `job_details` in particular represents real network work that would be
    // expensive to redo, though a bump does clear the attempts that came back
    // with nothing. See the end of the batch.
    conn.execute_batch(
        r#"
        DROP TABLE IF EXISTS items;

        CREATE TABLE items (
            id              INTEGER PRIMARY KEY AUTOINCREMENT,
            title           TEXT NOT NULL,
            source_platform TEXT NOT NULL,
            item_type       TEXT NOT NULL,
            url             TEXT NOT NULL,
            content_text    TEXT NOT NULL DEFAULT '',
            timestamp       TEXT NOT NULL,
            discipline      TEXT,
            relevance_score REAL,
            location        TEXT,
            location_tags   TEXT NOT NULL DEFAULT '[]',
            -- The simplify.jobs posting id, when the source knows one. Scraped
            -- source data rather than something derived on read, and stored
            -- because the enrichment pass runs off the database, not off the
            -- Vec the scrape happened to return.
            simplify_id     TEXT,
            -- The employer, kept out of `title` so it can be filtered,
            -- grouped and sorted on. Nullable: news and events have none.
            company         TEXT,
            -- Scrape-time facts. The enrichment pass discovers these too, and
            -- stores its answers in `job_details`; `attach_details` prefers
            -- the fetched value and falls back to whichever of these the list
            -- endpoint happened to carry.
            closes_at       TEXT,
            salary_min      REAL,
            salary_max      REAL,
            salary_currency TEXT,
            salary_period   TEXT,
            seniority       TEXT,
            -- Liveness, which is what retention keys on instead of `timestamp`.
            -- `timestamp` says when a posting was *written*, and a posting
            -- that has been open for ninety days is not a stale one — it is
            -- the one still hiring. `last_seen_at` is stamped by every scrape
            -- that returns the row; `missed` counts the scrapes that vouched
            -- for the row's scope and did not return it. See `sweep`.
            last_seen_at    TEXT NOT NULL,
            missed          INTEGER NOT NULL DEFAULT 0,
            -- URL is the listing's real identity. The old backend declared
            -- uniqueness on (title, source_platform), but it never actually
            -- wrote to the database, so the flaw never surfaced: Pitt CSC
            -- titles every row "Internship at {company}", which would collapse
            -- every distinct role at one company into a single item.
            UNIQUE (url)
        );

        CREATE INDEX IF NOT EXISTS idx_items_type ON items (item_type);
        CREATE INDEX IF NOT EXISTS idx_items_timestamp ON items (timestamp DESC);
        CREATE INDEX IF NOT EXISTS idx_items_closes ON items (closes_at);
        CREATE INDEX IF NOT EXISTS idx_items_company ON items (company);

        -- What each source did the last time it ran, so a refresh can skip the
        -- ones still inside their own freshness window and the settings page
        -- can say which one is failing. Dropped with `items` on purpose: it
        -- describes that cache, and a ledger that outlived an emptied cache
        -- would tell every source it was fresh and leave the feed empty.
        DROP TABLE IF EXISTS source_runs;
        CREATE TABLE source_runs (
            source      TEXT PRIMARY KEY,
            category    TEXT NOT NULL,
            last_run_at TEXT NOT NULL,
            -- Whether that run worked. A source that answered and found its
            -- list abandoned counts: it did its job, it just has nothing
            -- current to say, and re-asking in half an hour would not help.
            ok          INTEGER NOT NULL DEFAULT 1,
            last_ok_at  TEXT,
            last_count  INTEGER NOT NULL DEFAULT 0,
            last_error  TEXT
        );

        CREATE TABLE IF NOT EXISTS settings (
            key   TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );

        -- What the user did with an item, keyed by the same URL identity as
        -- `items`. Deliberately *not* a foreign key: the `items` cache is
        -- pruned at 60 days and dropped wholesale on a schema bump, and a
        -- starred listing has to outlive both. `snapshot` carries a serialized
        -- Item so the saved list can still render one the cache no longer has.
        CREATE TABLE IF NOT EXISTS item_state (
            url          TEXT PRIMARY KEY,
            saved_at     TEXT,
            dismissed_at TEXT,
            seen_at      TEXT,
            snapshot     TEXT
        );

        CREATE INDEX IF NOT EXISTS idx_state_saved ON item_state (saved_at);

        -- One row per posting whose description we have tried to fetch. Kept
        -- out of `items` on purpose: `save_items` overwrites `content_text` on
        -- every refresh, so a description stored there would be destroyed by
        -- the next scrape whose enrichment happened to fail.
        --
        -- This is also the ledger that makes enrichment incremental. A row
        -- here means "already attempted" — including a failure, so a dead link
        -- costs one request rather than one per refresh forever.
        CREATE TABLE IF NOT EXISTS job_details (
            url              TEXT PRIMARY KEY,
            description      TEXT,
            requirements     TEXT,
            responsibilities TEXT,
            perks            TEXT,
            tagged_skills    TEXT NOT NULL DEFAULT '[]',
            status           TEXT NOT NULL,
            fetched_at       TEXT NOT NULL
        );

        -- A schema bump is also when the handler chain in `scrapers::details`
        -- has changed, and "already attempted" is only a useful answer while
        -- the thing that attempted it is the same. Rows that came back with
        -- text are real work and stay; the ones that did not are exactly the
        -- postings a new handler exists to serve, and keeping them would lock
        -- the improvement out of every cache that already exists.
        DELETE FROM job_details WHERE status <> 'ok';

        -- And the ok rows that a fixed parser would now read differently. A
        -- description stored as one line of more than 400 characters was never
        -- split: simplify.jobs mirrors the employer's HTML and this used to
        -- flatten the whole posting into a single 5 KB run of text, which the
        -- UI could only render as a wall and `scrapers::sections` never got to
        -- see the headings of. There is no fixing those in place — the markup
        -- is gone — so they go back on the queue.
        DELETE FROM job_details
         WHERE status = 'ok'
           AND description IS NOT NULL
           AND instr(description, char(10)) = 0
           AND length(description) > 400;

        -- The résumés the user wrote, and the per-posting tailoring of them.
        -- Durable in the strongest sense in this file: the items cache can be
        -- rebuilt from the network and `job_details` can be refetched, but
        -- nothing anywhere can reconstruct somebody's work history. Created
        -- with IF NOT EXISTS and never dropped, whatever a schema bump does to
        -- the cache around them.
        CREATE TABLE IF NOT EXISTS resumes (
            id         TEXT PRIMARY KEY,
            name       TEXT NOT NULL,
            doc        TEXT NOT NULL,
            theme      TEXT NOT NULL,
            is_default INTEGER NOT NULL DEFAULT 0,
            updated_at TEXT NOT NULL
        );

        -- One posting's overrides over one résumé. Keyed by URL and
        -- deliberately not a foreign key to `items`, for the same reason
        -- `item_state` is not: the cache is pruned at 60 days, and the résumé
        -- you tailored for a job you applied to has to outlive the listing.
        CREATE TABLE IF NOT EXISTS resume_variants (
            url        TEXT NOT NULL,
            resume_id  TEXT NOT NULL,
            overrides  TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            PRIMARY KEY (url, resume_id)
        );

        CREATE INDEX IF NOT EXISTS idx_variant_resume ON resume_variants (resume_id);
        "#,
    )?;

    // `job_details` predates these columns and must survive the bump with its
    // rows intact — it represents real network work. So they are added in
    // place rather than by rebuilding the table. An existing `ok` row simply
    // reads back with no deadline, which is the honest answer: the fetch that
    // produced it was not looking for one.
    for (column, decl) in [
        ("closes_at", "TEXT"),
        ("salary_min", "REAL"),
        ("salary_max", "REAL"),
        ("salary_currency", "TEXT"),
        ("salary_period", "TEXT"),
    ] {
        add_column_if_missing(conn, "job_details", column, decl)?;
    }

    // Job Bank postings came back `ok` with no deadline, and an `ok` row is never
    // fetched again — so the one source that always publishes an "advertised
    // until" date has been reporting none. The parser looked for that heading
    // only as a section of its own, and on the live pages it sits inside the
    // "How to apply" container, which is skipped on purpose; it now reads the
    // page's `validThrough` directly (`scrapers::details::parse_job_bank`). The
    // rows read by the old parser go back on the queue. (Runs after the column
    // loop because `closes_at` does not exist on a store this predates.)
    conn.execute(
        "DELETE FROM job_details
         WHERE status = 'ok' AND closes_at IS NULL AND url LIKE '%jobbank.gc.ca%'",
        [],
    )?;

    // A store that already existed was scraped before there was a form to
    // ask, and holding its owner's feed hostage to one on upgrade would be
    // worse than the question. `version == 0` is a first launch, which is
    // the only case that has to answer before anything is fetched. This is
    // read from `user_version` rather than guessed from the cache: the cache
    // was just dropped and `clear_data` deletes `last_refresh`, so neither
    // can tell the two apart.
    if version > 0 {
        conn.execute(
            "INSERT OR IGNORE INTO settings (key, value) VALUES (?1, ?2)",
            params![ONBOARDED_KEY, Utc::now().to_rfc3339()],
        )?;
    }

    conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    Ok(())
}

/// Adds a column to a table that must not be dropped, skipping it when the
/// column is already there. SQLite has no `ADD COLUMN IF NOT EXISTS`, and
/// `PRAGMA table_info` is the documented way to ask.
fn add_column_if_missing(conn: &Connection, table: &str, column: &str, decl: &str) -> Result<()> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let existing: HashSet<String> = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .flatten()
        .collect();
    if existing.contains(column) {
        return Ok(());
    }
    // Table and column names here are literals from the caller above, never
    // user input.
    conn.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} {decl}"))?;
    Ok(())
}

/// Upserts on URL, so re-running a scrape refreshes existing listings in place
/// instead of duplicating them.
pub fn save_items(conn: &mut Connection, items: &[Item]) -> Result<usize> {
    save_items_at(conn, items, Utc::now())
}

/// [`save_items`] with the scrape's start time named, which is what stamps
/// `last_seen_at`. [`sweep`] is handed the same instant: a row is "unseen by
/// this run" exactly when its stamp is earlier than it.
pub fn save_items_at(
    conn: &mut Connection,
    items: &[Item],
    seen_at: DateTime<Utc>,
) -> Result<usize> {
    save_items_ranked(conn, items, seen_at, &[])
}

/// SQL that turns a source name into its place in `order`; anything not named
/// sorts last. With an empty `order` every source ties.
fn source_rank_sql(column: &str, order: &[&str]) -> String {
    if order.is_empty() {
        return "0".to_string();
    }
    let arms: String = order
        .iter()
        .enumerate()
        .map(|(at, name)| format!(" WHEN '{}' THEN {at}", name.replace('\'', "''")))
        .collect();
    format!("CASE {column}{arms} ELSE 9999 END")
}

/// [`save_items_at`] for a scrape that arrives in pieces.
///
/// One URL can be offered by several sources, and which source *owns* the row
/// (its title, text and date) used to be settled before anything was stored:
/// `finish` kept the registry-first copy. When each source is written as it
/// finishes, the copies arrive in whatever order the network allows, so the
/// rule has to live in the write. `order` is the registry order; a row is
/// overwritten when it was last seen by an earlier run, or when the incoming
/// source ranks at or before the one that owns it. Otherwise the incoming copy
/// only fills gaps and counts as a sighting. The same two batches therefore
/// leave the same row in either order.
pub fn save_items_ranked(
    conn: &mut Connection,
    items: &[Item],
    seen_at: DateTime<Utc>,
    order: &[&str],
) -> Result<usize> {
    let seen_at = seen_at.to_rfc3339();
    let own = format!(
        "(items.last_seen_at < excluded.last_seen_at OR {} <= {})",
        source_rank_sql("excluded.source_platform", order),
        source_rank_sql("items.source_platform", order),
    );
    let tx = conn.transaction()?;
    {
        let mut stmt = tx.prepare(&format!(
            r#"
            INSERT INTO items
                (title, source_platform, item_type, url, content_text,
                 timestamp, discipline, relevance_score, location, location_tags,
                 simplify_id, company, closes_at, salary_min, salary_max,
                 salary_currency, salary_period, seniority, last_seen_at, missed)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14,
                    ?15, ?16, ?17, ?18, ?19, 0)
            ON CONFLICT (url) DO UPDATE SET
                title           = CASE WHEN {own} THEN excluded.title ELSE items.title END,
                source_platform = CASE WHEN {own} THEN excluded.source_platform ELSE items.source_platform END,
                item_type       = CASE WHEN {own} THEN excluded.item_type ELSE items.item_type END,
                content_text    = CASE WHEN {own} THEN excluded.content_text ELSE items.content_text END,
                timestamp       = CASE WHEN {own} THEN excluded.timestamp ELSE items.timestamp END,
                discipline      = CASE WHEN {own} THEN excluded.discipline ELSE items.discipline END,
                relevance_score = CASE WHEN {own} THEN excluded.relevance_score ELSE items.relevance_score END,
                location        = CASE WHEN {own} THEN excluded.location ELSE items.location END,
                location_tags   = CASE WHEN {own} THEN excluded.location_tags ELSE items.location_tags END,
                -- Only ever gained, never cleared: one source knowing the id
                -- and another not should not lose it on the second write. The
                -- owner's value wins when both have one.
                simplify_id     = CASE WHEN {own} THEN COALESCE(excluded.simplify_id, items.simplify_id) ELSE COALESCE(items.simplify_id, excluded.simplify_id) END,
                -- Same rule, same reason: two sources can carry the same
                -- posting and only one of them publish a deadline or a pay
                -- range. Whichever write comes second must not erase what the
                -- first one learned.
                company         = CASE WHEN {own} THEN COALESCE(excluded.company, items.company) ELSE COALESCE(items.company, excluded.company) END,
                closes_at       = CASE WHEN {own} THEN COALESCE(excluded.closes_at, items.closes_at) ELSE COALESCE(items.closes_at, excluded.closes_at) END,
                salary_min      = CASE WHEN {own} THEN COALESCE(excluded.salary_min, items.salary_min) ELSE COALESCE(items.salary_min, excluded.salary_min) END,
                salary_max      = CASE WHEN {own} THEN COALESCE(excluded.salary_max, items.salary_max) ELSE COALESCE(items.salary_max, excluded.salary_max) END,
                salary_currency = CASE WHEN {own} THEN COALESCE(excluded.salary_currency, items.salary_currency) ELSE COALESCE(items.salary_currency, excluded.salary_currency) END,
                salary_period   = CASE WHEN {own} THEN COALESCE(excluded.salary_period, items.salary_period) ELSE COALESCE(items.salary_period, excluded.salary_period) END,
                seniority       = CASE WHEN {own} THEN COALESCE(excluded.seniority, items.seniority) ELSE COALESCE(items.seniority, excluded.seniority) END,
                last_seen_at    = excluded.last_seen_at,
                missed          = 0
            "#,
        ))?;

        for item in items {
            stmt.execute(params![
                item.title,
                item.source_platform,
                item.item_type.as_str(),
                item.url,
                item.content_text,
                item.timestamp.to_rfc3339(),
                item.discipline,
                item.relevance_score,
                item.location,
                serde_json::to_string(&item.location_tags)?,
                item.simplify_id,
                item.company,
                item.closes_at.map(|d| d.to_rfc3339()),
                item.salary_min,
                item.salary_max,
                item.salary_currency,
                item.salary_period,
                item.seniority,
                seen_at,
            ])?;
        }
    }
    tx.commit()?;
    Ok(items.len())
}

/// Opportunities in the cache, for the ceiling check.
pub fn opportunity_count(conn: &Connection) -> Result<usize> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM items WHERE item_type IN ('Internship', 'Job')",
        [],
        |row| row.get(0),
    )?;
    Ok(n as usize)
}

/// Every opportunity's URL, for reading the employer boards out of them.
pub fn opportunity_urls(conn: &Connection) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT url FROM items WHERE item_type IN ('Internship', 'Job')
           AND (url LIKE '%greenhouse.io/%' OR url LIKE '%lever.co/%'
             OR url LIKE '%ashbyhq.com/%' OR url LIKE '%smartrecruiters.com/%'
             OR url LIKE '%workable.com/%')",
    )?;
    let rows = stmt.query_map([], |row| row.get(0))?;
    Ok(rows.flatten().collect())
}

/// Deletes the given rows except any the reader has starred. Returns how many
/// went.
pub fn delete_unsaved(conn: &mut Connection, urls: &[String]) -> Result<usize> {
    let tx = conn.transaction()?;
    let mut gone = 0;
    {
        let mut stmt = tx.prepare(
            "DELETE FROM items WHERE url = ?1
               AND url NOT IN (SELECT url FROM item_state WHERE saved_at IS NOT NULL)",
        )?;
        for url in urls {
            gone += stmt.execute([url])?;
        }
    }
    tx.commit()?;
    Ok(gone)
}

pub fn load_items(conn: &Connection) -> Result<Vec<Item>> {
    load_items_where(conn, "ORDER BY timestamp DESC", [])
}

/// The shared row mapping, so a single-item read and a whole-cache read cannot
/// disagree about what an `items` row means.
fn load_items_where<P: rusqlite::Params>(
    conn: &Connection,
    tail: &str,
    params: P,
) -> Result<Vec<Item>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT title, source_platform, item_type, url, content_text,
                timestamp, discipline, relevance_score, location, location_tags,
                simplify_id, company, closes_at, salary_min, salary_max,
                salary_currency, salary_period, seniority
         FROM items {tail}"
    ))?;

    let rows = stmt.query_map(params, |row| {
        let ts: String = row.get(5)?;
        let tags: String = row.get(9)?;
        Ok(Item {
            title: row.get(0)?,
            source_platform: row.get(1)?,
            item_type: ItemType::from_label(&row.get::<_, String>(2)?),
            url: row.get(3)?,
            content_text: row.get(4)?,
            timestamp: DateTime::parse_from_rfc3339(&ts)
                .map(|d| d.with_timezone(&Utc))
                .unwrap_or_else(|_| Utc.timestamp_opt(0, 0).unwrap()),
            discipline: row.get(6)?,
            relevance_score: row.get(7)?,
            location: row.get(8)?,
            location_tags: serde_json::from_str(&tags).unwrap_or_default(),
            simplify_id: row.get(10)?,
            company: row.get(11)?,
            closes_at: row
                .get::<_, Option<String>>(12)?
                .and_then(|s| parse_rfc3339(&s)),
            salary_min: row.get(13)?,
            salary_max: row.get(14)?,
            salary_currency: row.get(15)?,
            salary_period: row.get(16)?,
            seniority: row.get(17)?,
            // Derived on read: `annotate` fills the saved/seen flags from
            // `item_state`, `attach_details` fills the fetched posting from
            // `job_details`, and `rank::personalize` fills the interest and
            // skill lists.
            matched_interests: Vec::new(),
            required_skills: Vec::new(),
            key_skills: Vec::new(),
            matched_skills: Vec::new(),
            company_tier: None,
            score_breakdown: Vec::new(),
            merit: None,
            last_call: false,
            description: None,
            requirements: None,
            responsibilities: None,
            perks: None,
            tagged_skills: Vec::new(),
            saved: false,
            seen: false,
        })
    })?;

    Ok(rows.filter_map(Result::ok).collect())
}

/// Reads a stored RFC 3339 timestamp, discarding one we cannot parse rather
/// than dropping the whole row over it.
fn parse_rfc3339(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|d| d.with_timezone(&Utc))
}

// --- liveness: what stays in the cache ---

/// How long each kind of row is kept. One struct so a test can say "a day"
/// without waiting one, and so the numbers are read in a single place.
///
/// The rule underneath all of them is that **age is not a reason to drop a
/// posting**. A role that has been open for ninety days is the one still
/// hiring, and a hackathon that opened in the summer can close in the winter;
/// both used to be deleted for their `timestamp`. A posting leaves when it
/// stops being *offered* — its source stopped listing it, or its deadline
/// passed — and only news, which has no such thing, ages out by date.
#[derive(Clone, Debug)]
pub struct Retention {
    /// Scrapes that must vouch for a posting's scope, and not return it,
    /// before it is let go. One is not enough: a board that answered with half
    /// its postings on a bad day would otherwise empty the feed.
    pub miss_limit: i64,
    /// ...and this much time must have passed since it was last seen, so a
    /// reader hammering Refresh cannot spend all the misses in a minute.
    pub miss_gap: chrono::Duration,
    /// A posting is kept this long past its own deadline, so "Closed" stays
    /// visible for a while instead of a result vanishing on the day.
    pub opportunity_grace: chrono::Duration,
    /// Same for events, which are shown as happening until they are over.
    pub event_grace: chrono::Duration,
    /// The ceiling on silence for anything that is not news: unseen by every
    /// scrape for this long, it goes whatever else is true of it. Also what
    /// bounds the sources that are sampled rather than enumerated.
    pub backstop: chrono::Duration,
    /// News, the one kind that does age out by date.
    pub article_age: chrono::Duration,
}

impl Default for Retention {
    fn default() -> Self {
        Retention {
            miss_limit: 3,
            miss_gap: chrono::Duration::hours(24),
            opportunity_grace: chrono::Duration::days(7),
            event_grace: chrono::Duration::days(1),
            backstop: chrono::Duration::days(21),
            article_age: chrono::Duration::days(60),
        }
    }
}

/// A set of rows one scrape can speak for: everything one source carries, or
/// one employer's rows under it (`company: Some`).
///
/// The employer form exists because an ATS source is forty boards behind one
/// name, and a board that errors is swallowed and contributes nothing while
/// the source still reports success. Scoping the sweep to the source would
/// read that silence as "every posting on that board is gone".
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Scope {
    pub source: String,
    pub company: Option<String>,
}

/// What a sweep removed, by reason, for the log.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct SweepStats {
    /// Unseen by `miss_limit` scrapes that vouched for them.
    pub vanished: usize,
    /// Opportunities past their deadline by more than the grace.
    pub closed: usize,
    /// Events that are over.
    pub ended: usize,
    /// Not seen by anything for the whole backstop.
    pub stale: usize,
    /// News older than `article_age`.
    pub articles: usize,
}

/// Removes what is no longer on offer. Run after [`save_items_at`] with the
/// same `run_start`, so a row this scrape returned has already been stamped
/// and a row it did not still carries an earlier one.
///
/// `alive` is the scopes this scrape returned at least one row for, built by
/// the caller from its sources' retention policy. A scope that returned
/// nothing — because it failed, or because its source was skipped — is not in
/// it, so its rows are never charged a miss: the failure mode of an empty
/// answer is a stale row, not a deleted one.
///
/// `start_dated` names the sources whose `timestamp` is the day the thing
/// *starts* (Luma), so it can stand in for an end date. For every other event
/// `timestamp` is when it was announced and must not.
pub fn sweep(
    conn: &mut Connection,
    now: DateTime<Utc>,
    run_start: DateTime<Utc>,
    alive: &HashSet<Scope>,
    start_dated: &[&str],
    rules: &Retention,
) -> Result<SweepStats> {
    let run_start_s = run_start.to_rfc3339();
    let tx = conn.transaction()?;

    // A temp table rather than a parameter per scope: there is a scope for
    // every employer board, and one statement over the table is one pass.
    tx.execute_batch(
        "CREATE TEMP TABLE IF NOT EXISTS alive_scope (
             source  TEXT NOT NULL,
             company TEXT NOT NULL,
             PRIMARY KEY (source, company)
         ) WITHOUT ROWID;
         DELETE FROM alive_scope;",
    )?;
    {
        let mut insert =
            tx.prepare("INSERT OR IGNORE INTO alive_scope (source, company) VALUES (?1, ?2)")?;
        for scope in alive {
            insert.execute(params![
                scope.source,
                scope.company.as_deref().unwrap_or("")
            ])?;
        }
    }
    tx.execute(
        "UPDATE items SET missed = missed + 1
         WHERE item_type <> 'Article'
           AND last_seen_at < ?1
           AND EXISTS (SELECT 1 FROM alive_scope a
                       WHERE a.source = items.source_platform
                         AND (a.company = '' OR a.company = items.company))",
        params![run_start_s],
    )?;
    tx.execute_batch("DELETE FROM alive_scope")?;

    let vanished = tx.execute(
        "DELETE FROM items
         WHERE item_type <> 'Article' AND missed >= ?1 AND last_seen_at < ?2",
        params![rules.miss_limit, (run_start - rules.miss_gap).to_rfc3339()],
    )?;

    // The fetched deadline wins over the list endpoint's, exactly as
    // `attach_details` decides it — most deadlines are found by the detail
    // pass and live only in `job_details`.
    let closed = tx.execute(
        "DELETE FROM items
         WHERE item_type IN ('Job', 'Internship')
           AND COALESCE((SELECT d.closes_at FROM job_details d WHERE d.url = items.url),
                        items.closes_at) < ?1",
        params![(now - rules.opportunity_grace).to_rfc3339()],
    )?;

    let event_cutoff = (now - rules.event_grace).to_rfc3339();
    let mut ended = tx.execute(
        "DELETE FROM items
         WHERE item_type = 'Event' AND closes_at IS NOT NULL AND closes_at < ?1",
        params![event_cutoff],
    )?;
    for source in start_dated {
        ended += tx.execute(
            "DELETE FROM items
             WHERE item_type = 'Event' AND closes_at IS NULL
               AND source_platform = ?1 AND timestamp < ?2",
            params![source, event_cutoff],
        )?;
    }

    let stale = tx.execute(
        "DELETE FROM items WHERE item_type <> 'Article' AND last_seen_at < ?1",
        params![(now - rules.backstop).to_rfc3339()],
    )?;

    let articles = tx.execute(
        "DELETE FROM items WHERE item_type = 'Article' AND timestamp < ?1",
        params![(now - rules.article_age).to_rfc3339()],
    )?;

    tx.commit()?;
    Ok(SweepStats {
        vanished,
        closed,
        ended,
        stale,
        articles,
    })
}

// --- per-source run ledger ---

/// What one source did the last time it ran.
#[derive(Clone, Debug, PartialEq)]
pub struct SourceRun {
    pub source: String,
    pub category: String,
    /// When it last ran, whatever came of it. This is what decides whether the
    /// source is due again.
    pub last_run_at: DateTime<Utc>,
    /// Whether that run worked. `false` shortens the wait before the next one.
    pub ok: bool,
    /// When it last *succeeded*. A failing run leaves this alone, so the
    /// settings page can say "last worked two days ago" rather than nothing.
    pub last_ok_at: Option<DateTime<Utc>>,
    pub last_count: i64,
    /// Why the last run failed, or what a source that ran fine had to say
    /// about itself ("repository dormant"). Shown as a note, not as an error,
    /// when `ok` is true.
    pub last_error: Option<String>,
}

/// Upserts the ledger. A run with `last_ok_at: None` keeps whatever success
/// was recorded before it.
pub fn record_runs(conn: &mut Connection, runs: &[SourceRun]) -> Result<()> {
    let tx = conn.transaction()?;
    {
        let mut stmt = tx.prepare(
            "INSERT INTO source_runs
                 (source, category, last_run_at, ok, last_ok_at, last_count, last_error)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT (source) DO UPDATE SET
                 category    = excluded.category,
                 last_run_at = excluded.last_run_at,
                 ok          = excluded.ok,
                 last_ok_at  = COALESCE(excluded.last_ok_at, source_runs.last_ok_at),
                 last_count  = excluded.last_count,
                 last_error  = excluded.last_error",
        )?;
        for run in runs {
            stmt.execute(params![
                run.source,
                run.category,
                run.last_run_at.to_rfc3339(),
                run.ok,
                run.last_ok_at.map(|d| d.to_rfc3339()),
                run.last_count,
                run.last_error,
            ])?;
        }
    }
    tx.commit()?;
    Ok(())
}

pub fn load_source_runs(conn: &Connection) -> Result<Vec<SourceRun>> {
    let mut stmt = conn.prepare(
        "SELECT source, category, last_run_at, ok, last_ok_at, last_count, last_error
         FROM source_runs",
    )?;
    let rows = stmt.query_map([], |row| {
        let ran: String = row.get(2)?;
        Ok(SourceRun {
            source: row.get(0)?,
            category: row.get(1)?,
            last_run_at: parse_rfc3339(&ran).unwrap_or_else(|| Utc.timestamp_opt(0, 0).unwrap()),
            ok: row.get(3)?,
            last_ok_at: row
                .get::<_, Option<String>>(4)?
                .and_then(|s| parse_rfc3339(&s)),
            last_count: row.get(5)?,
            last_error: row.get(6)?,
        })
    })?;
    Ok(rows.flatten().collect())
}

/// Which kinds of row the reader asked to have. Plain flags rather than the
/// preferences type, so the store does not depend on the thing that owns them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wanted {
    pub internships: bool,
    pub jobs: bool,
    pub news: bool,
    pub events: bool,
}

/// Deletes every row the reader no longer wants — a switched-off kind, or a
/// switched-off source.
///
/// Needed because the sweep never visits what is not being scraped: without
/// this a category turned off in Settings would stay in the feed forever,
/// frozen at the moment it was disabled. An *internship* is `item_type ==
/// 'Internship'` or a role whose title said "Intern", which is the same rule
/// `ScrapePrefs::admits` applies at ingest; every other opportunity is a job.
pub fn purge_unwanted(
    conn: &Connection,
    wanted: Wanted,
    disabled_sources: &[String],
) -> Result<usize> {
    let mut removed = conn.execute(
        "DELETE FROM items WHERE
             (item_type = 'Article' AND ?3 = 0)
          OR (item_type = 'Event' AND ?4 = 0)
          OR (item_type IN ('Job', 'Internship') AND
                CASE WHEN item_type = 'Internship' OR seniority = 'Intern'
                     THEN ?1 = 0 ELSE ?2 = 0 END)",
        params![wanted.internships, wanted.jobs, wanted.news, wanted.events],
    )?;
    for source in disabled_sources {
        removed += conn.execute(
            "DELETE FROM items WHERE source_platform = ?1",
            params![source],
        )?;
    }
    Ok(removed)
}

/// Forgets these sources' runs, which is how a source is made due again: a
/// source with no row has never run.
pub fn forget_source_runs(conn: &Connection, sources: &[String]) -> Result<usize> {
    let mut removed = 0;
    for source in sources {
        removed += conn.execute("DELETE FROM source_runs WHERE source = ?1", params![source])?;
    }
    Ok(removed)
}

// --- item state: saved / dismissed / seen ---

/// The three durable per-item flags, as URL sets. Loaded once per read so
/// annotating a 400-item feed stays a hash lookup rather than 400 queries.
#[derive(Default)]
pub struct ItemStates {
    pub saved: HashSet<String>,
    pub dismissed: HashSet<String>,
    pub seen: HashSet<String>,
}

pub fn load_states(conn: &Connection) -> Result<ItemStates> {
    let mut stmt = conn.prepare("SELECT url, saved_at, dismissed_at, seen_at FROM item_state")?;
    let mut states = ItemStates::default();

    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, Option<String>>(1)?,
            row.get::<_, Option<String>>(2)?,
            row.get::<_, Option<String>>(3)?,
        ))
    })?;

    for (url, saved, dismissed, seen) in rows.flatten() {
        if saved.is_some() {
            states.saved.insert(url.clone());
        }
        if dismissed.is_some() {
            states.dismissed.insert(url.clone());
        }
        if seen.is_some() {
            states.seen.insert(url);
        }
    }
    Ok(states)
}

/// Stamps the saved/seen flags onto items that carry them. Dismissal is left to
/// the caller: the feed hides those rows, but the saved list must not.
pub fn annotate(items: &mut [Item], states: &ItemStates) {
    for item in items {
        item.saved = states.saved.contains(&item.url);
        item.seen = states.seen.contains(&item.url);
    }
}

// --- fetched job descriptions ---

/// Reads every stored description, keyed by URL, for [`attach_details`].
pub fn load_details(conn: &Connection) -> Result<HashMap<String, JobDetail>> {
    let mut stmt = conn.prepare(
        "SELECT url, description, requirements, responsibilities, perks,
                tagged_skills, status, closes_at, salary_min, salary_max,
                salary_currency, salary_period
         FROM job_details",
    )?;

    let rows = stmt.query_map([], |row| {
        let tagged: String = row.get(5)?;
        let status: String = row.get(6)?;
        Ok((
            row.get::<_, String>(0)?,
            JobDetail {
                description: row.get(1)?,
                requirements: row.get(2)?,
                responsibilities: row.get(3)?,
                perks: row.get(4)?,
                tagged_skills: serde_json::from_str(&tagged).unwrap_or_default(),
                closes_at: row
                    .get::<_, Option<String>>(7)?
                    .and_then(|s| parse_rfc3339(&s)),
                salary_min: row.get(8)?,
                salary_max: row.get(9)?,
                salary_currency: row.get(10)?,
                salary_period: row.get(11)?,
                status: DetailStatus::from_label(&status),
            },
        ))
    })?;

    Ok(rows.flatten().collect())
}

/// Stamps fetched descriptions onto the items that have one. The counterpart
/// to [`annotate`], and like it a no-op for items we know nothing about.
pub fn attach_details(items: &mut [Item], details: &HashMap<String, JobDetail>) {
    for item in items {
        let Some(detail) = details.get(&item.url) else {
            continue;
        };
        item.description = detail.description.clone();
        item.requirements = detail.requirements.clone();
        item.responsibilities = detail.responsibilities.clone();
        item.perks = detail.perks.clone();
        item.tagged_skills = detail.tagged_skills.clone();
        // The posting's own page outranks whatever the list endpoint said —
        // but only where it actually found something. A fetch that failed
        // must not blank a deadline the scrape already knew.
        if detail.closes_at.is_some() {
            item.closes_at = detail.closes_at;
        }
        if detail.salary_min.is_some() || detail.salary_max.is_some() {
            item.salary_min = detail.salary_min;
            item.salary_max = detail.salary_max;
            item.salary_currency = detail.salary_currency.clone();
            item.salary_period = detail.salary_period.clone();
        }
    }
}

/// Records what one fetch found — including that it found nothing, which is
/// what stops a dead link being retried on every refresh.
pub fn save_details(conn: &mut Connection, rows: &[(String, JobDetail)]) -> Result<usize> {
    let now = Utc::now().to_rfc3339();
    let tx = conn.transaction()?;
    {
        let mut stmt = tx.prepare(
            r#"
            INSERT INTO job_details
                (url, description, requirements, responsibilities, perks,
                 tagged_skills, status, fetched_at, closes_at, salary_min,
                 salary_max, salary_currency, salary_period)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
            ON CONFLICT (url) DO UPDATE SET
                description      = excluded.description,
                requirements     = excluded.requirements,
                responsibilities = excluded.responsibilities,
                perks            = excluded.perks,
                tagged_skills    = excluded.tagged_skills,
                status           = excluded.status,
                fetched_at       = excluded.fetched_at,
                closes_at        = excluded.closes_at,
                salary_min       = excluded.salary_min,
                salary_max       = excluded.salary_max,
                salary_currency  = excluded.salary_currency,
                salary_period    = excluded.salary_period
            "#,
        )?;
        for (url, detail) in rows {
            stmt.execute(params![
                url,
                detail.description,
                detail.requirements,
                detail.responsibilities,
                detail.perks,
                serde_json::to_string(&detail.tagged_skills)?,
                detail.status.as_str(),
                now,
                detail.closes_at.map(|d| d.to_rfc3339()),
                detail.salary_min,
                detail.salary_max,
                detail.salary_currency,
                detail.salary_period,
            ])?;
        }
    }
    tx.commit()?;
    Ok(rows.len())
}

/// Every posting we have already tried to fetch, successfully or not.
///
/// This is the "already attempted" ledger that makes enrichment incremental.
/// It is returned as a set rather than used as a `NOT IN` subquery because the
/// work queue is now ordered by relevance, which is computed in memory — SQL
/// cannot see a company's tier or the reader's skills.
pub fn urls_with_details(conn: &Connection) -> Result<HashSet<String>> {
    let mut stmt = conn.prepare("SELECT url FROM job_details")?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
    Ok(rows.flatten().collect())
}

/// Drops descriptions for postings that have aged out of the cache. Mirrors
/// [`prune_orphan_states`], including sparing anything the user has starred —
/// the saved list renders those from a snapshot and still wants their body.
pub fn prune_orphan_details(conn: &Connection) -> Result<usize> {
    Ok(conn.execute(
        "DELETE FROM job_details
         WHERE url NOT IN (SELECT url FROM items)
           AND url NOT IN (SELECT url FROM item_state WHERE saved_at IS NOT NULL)",
        [],
    )?)
}

/// Upserts one column of `item_state` to a timestamp or NULL, creating the row
/// if this is the first thing the user has done with the item.
fn set_flag(conn: &Connection, url: &str, column: &str, on: bool) -> Result<()> {
    let now = on.then(|| Utc::now().to_rfc3339());
    // `column` is never user input — every caller passes a literal below.
    conn.execute(
        &format!(
            "INSERT INTO item_state (url, {column}) VALUES (?1, ?2)
             ON CONFLICT (url) DO UPDATE SET {column} = excluded.{column}"
        ),
        params![url, now],
    )?;
    Ok(())
}

/// Stars an item. The snapshot is what lets it survive the `items` cache being
/// pruned or rebuilt, so it is written on save and left alone on unsave.
pub fn set_saved(conn: &Connection, url: &str, saved: bool, snapshot: Option<&Item>) -> Result<()> {
    set_flag(conn, url, "saved_at", saved)?;
    if saved {
        restore_application(conn, url)?;
        if let Some(item) = snapshot {
            conn.execute(
                "UPDATE item_state SET snapshot = ?2 WHERE url = ?1",
                params![url, serde_json::to_string(item)?],
            )?;
        }
    }
    Ok(())
}

pub fn set_dismissed(conn: &Connection, url: &str, dismissed: bool) -> Result<()> {
    set_flag(conn, url, "dismissed_at", dismissed)
}

pub fn mark_seen(conn: &Connection, url: &str) -> Result<()> {
    set_flag(conn, url, "seen_at", true)
}

/// Saved items, newest star first. Reads the snapshot rather than joining
/// `items`, so a role starred two months ago still renders after the cache has
/// pruned it.
pub fn load_saved(conn: &Connection) -> Result<Vec<Item>> {
    let mut stmt = conn.prepare(
        "SELECT snapshot, seen_at FROM item_state
         WHERE saved_at IS NOT NULL AND snapshot IS NOT NULL
         ORDER BY saved_at DESC",
    )?;

    let rows = stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
    })?;

    Ok(rows
        .flatten()
        .filter_map(|(json, seen)| {
            let mut item: Item = serde_json::from_str(&json).ok()?;
            item.saved = true;
            item.seen = seen.is_some();
            Some(item)
        })
        .collect())
}

/// Un-hides everything the user has dismissed. Offered in Settings because a
/// dismissal is otherwise permanent and there is no per-item undo after the
/// card leaves the screen.
pub fn clear_dismissed(conn: &Connection) -> Result<usize> {
    Ok(conn.execute("UPDATE item_state SET dismissed_at = NULL", [])?)
}

/// Wipes everything the app collected — the item cache, the fetched postings,
/// and every save, dismissal and read mark — while leaving `settings` alone, so
/// the field, interests and skills the user typed in survive. `last_refresh`
/// is the one setting that goes: it describes the cache, not the user, and
/// leaving it behind would make the now-empty store look fresh and stop the
/// next non-forced refresh from running. The run ledger goes for the same
/// reason, and it is the one that would actually bite: every source would
/// read as freshly scraped over a cache with nothing in it.
///
/// `application_history` stays, with the résumés and pasted postings: where
/// you applied and how it went is your record, not something a refresh can
/// bring back. Saving the role again restores its status from it.
pub fn clear_data(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "DELETE FROM item_state;
         DELETE FROM job_details;
         DELETE FROM items;
         DELETE FROM source_runs;
         DELETE FROM settings WHERE key = 'last_refresh';",
    )?;
    // Deleting rows only frees pages inside the file. The point of the button
    // is that the data is gone, so hand the space back to the disk too.
    conn.execute_batch("VACUUM")?;
    Ok(())
}

/// Drops state rows that no longer matter: seen or dismissed, never saved, and
/// no longer backed by a cached item. Without this the table grows forever as
/// listings churn.
pub fn prune_orphan_states(conn: &Connection) -> Result<usize> {
    Ok(conn.execute(
        "DELETE FROM item_state
         WHERE saved_at IS NULL
           AND url NOT IN (SELECT url FROM items)",
        [],
    )?)
}

pub fn get_setting(conn: &Connection, key: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            params![key],
            |r| r.get(0),
        )
        .optional()?)
}

pub fn set_setting(conn: &Connection, key: &str, value: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

// --- résumés -----------------------------------------------------------
//
// Two tables, both durable. `clear_data` above deliberately leaves them
// alone: that button empties the *feed cache*, and a résumé is not cache —
// nothing could rebuild it. Variants survive the same way, so tailoring a job
// again after a clear finds the work you already did on it.

/// One row of the résumé picker.
pub struct ResumeRow {
    pub id: String,
    pub name: String,
    pub is_default: bool,
    pub updated_at: String,
}

/// A stored résumé, with `doc` and `theme` still as the JSON they are held as.
/// Parsing them is `commands`' job, so this module stays free of the résumé
/// model the way it is free of every other domain type.
pub struct StoredResume {
    pub id: String,
    pub name: String,
    pub doc: String,
    pub theme: String,
    pub is_default: bool,
}

pub fn list_resumes(conn: &Connection) -> Result<Vec<ResumeRow>> {
    let mut stmt = conn.prepare(
        "SELECT id, name, is_default, updated_at FROM resumes
         ORDER BY is_default DESC, updated_at DESC",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok(ResumeRow {
                id: r.get(0)?,
                name: r.get(1)?,
                is_default: r.get::<_, i64>(2)? != 0,
                updated_at: r.get(3)?,
            })
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn load_resume(conn: &Connection, id: &str) -> Result<Option<StoredResume>> {
    Ok(conn
        .query_row(
            "SELECT id, name, doc, theme, is_default FROM resumes WHERE id = ?1",
            params![id],
            |r| {
                Ok(StoredResume {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    doc: r.get(2)?,
                    theme: r.get(3)?,
                    is_default: r.get::<_, i64>(4)? != 0,
                })
            },
        )
        .optional()?)
}

/// The résumé to open when nothing else is specified: the flagged one, else
/// the most recently edited. Falling back rather than returning nothing means
/// a database whose default flag was somehow lost still opens on a résumé.
pub fn default_resume(conn: &Connection) -> Result<Option<StoredResume>> {
    let id: Option<String> = conn
        .query_row(
            "SELECT id FROM resumes ORDER BY is_default DESC, updated_at DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    match id {
        Some(id) => load_resume(conn, &id),
        None => Ok(None),
    }
}

pub fn save_resume(
    conn: &Connection,
    id: &str,
    name: &str,
    doc: &str,
    theme: &str,
    now: &str,
) -> Result<()> {
    conn.execute(
        "INSERT INTO resumes (id, name, doc, theme, is_default, updated_at)
         VALUES (?1, ?2, ?3, ?4, COALESCE((SELECT is_default FROM resumes WHERE id = ?1), 0), ?5)
         ON CONFLICT (id) DO UPDATE SET
             name = excluded.name,
             doc = excluded.doc,
             theme = excluded.theme,
             updated_at = excluded.updated_at",
        params![id, name, doc, theme, now],
    )?;
    // The very first résumé is the default, or the picker would open on
    // nothing until the user thought to set one.
    conn.execute(
        "UPDATE resumes SET is_default = 1
          WHERE id = ?1 AND NOT EXISTS (SELECT 1 FROM resumes WHERE is_default = 1)",
        params![id],
    )?;
    Ok(())
}

/// Deletes a résumé and every tailoring of it, in one transaction — a variant
/// whose résumé is gone can never be applied to anything.
pub fn delete_resume(conn: &mut Connection, id: &str) -> Result<()> {
    let tx = conn.transaction()?;
    tx.execute(
        "DELETE FROM resume_variants WHERE resume_id = ?1",
        params![id],
    )?;
    tx.execute("DELETE FROM resumes WHERE id = ?1", params![id])?;
    // Deleting the default would otherwise leave the set with none.
    tx.execute(
        "UPDATE resumes SET is_default = 1
          WHERE id = (SELECT id FROM resumes ORDER BY updated_at DESC LIMIT 1)
            AND NOT EXISTS (SELECT 1 FROM resumes WHERE is_default = 1)",
        [],
    )?;
    tx.commit()?;
    Ok(())
}

pub fn set_default_resume(conn: &mut Connection, id: &str) -> Result<()> {
    let tx = conn.transaction()?;
    tx.execute("UPDATE resumes SET is_default = 0", [])?;
    tx.execute(
        "UPDATE resumes SET is_default = 1 WHERE id = ?1",
        params![id],
    )?;
    tx.commit()?;
    Ok(())
}

pub fn load_variant(conn: &Connection, url: &str, resume_id: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT overrides FROM resume_variants WHERE url = ?1 AND resume_id = ?2",
            params![url, resume_id],
            |r| r.get(0),
        )
        .optional()?)
}

pub fn save_variant(
    conn: &Connection,
    url: &str,
    resume_id: &str,
    overrides: &str,
    now: &str,
) -> Result<()> {
    conn.execute(
        "INSERT INTO resume_variants (url, resume_id, overrides, updated_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (url, resume_id) DO UPDATE SET
             overrides = excluded.overrides,
             updated_at = excluded.updated_at",
        params![url, resume_id, overrides, now],
    )?;
    Ok(())
}

pub fn delete_variant(conn: &Connection, url: &str, resume_id: &str) -> Result<()> {
    conn.execute(
        "DELETE FROM resume_variants WHERE url = ?1 AND resume_id = ?2",
        params![url, resume_id],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mem() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();
        ensure_text_index(&conn).unwrap();
        ensure_application_columns(&conn).unwrap();
        ensure_application_history(&conn).unwrap();
        conn
    }

    // --- application tracker ---

    #[test]
    fn a_saved_role_carries_its_application_and_keeps_it_through_an_unsave() {
        let conn = mem();
        let url = "https://jobs.test/1";
        // Not saved: refused, so nothing is tracked on a row the cache will prune.
        assert!(set_application(&conn, url, Some("applied"), None).is_err());

        set_saved(&conn, url, true, None).unwrap();
        set_application(&conn, url, Some("applied"), Some("  referred by Sam  ")).unwrap();
        let apps = load_applications(&conn).unwrap();
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].status.as_deref(), Some("applied"));
        assert_eq!(apps[0].note.as_deref(), Some("referred by Sam"));
        let first_at = apps[0].updated_at.clone();
        assert!(first_at.is_some());

        // Editing only the note does not move the status date.
        set_application(&conn, url, Some("applied"), Some("follow up Friday")).unwrap();
        assert_eq!(load_applications(&conn).unwrap()[0].updated_at, first_at);

        assert!(set_application(&conn, url, Some("hired"), None).is_err());

        // An unsave hides it; an Undo (re-save) brings it back intact.
        set_saved(&conn, url, false, None).unwrap();
        assert!(load_applications(&conn).unwrap().is_empty());
        set_saved(&conn, url, true, None).unwrap();
        assert_eq!(
            load_applications(&conn).unwrap()[0].status.as_deref(),
            Some("applied")
        );
    }

    #[test]
    fn the_application_columns_arrive_on_an_existing_store_and_survive_a_bump() {
        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();
        // A store from before the tracker: a saved row and no columns for it.
        conn.execute(
            "INSERT INTO item_state (url, saved_at) VALUES ('https://jobs.test/2', 't')",
            [],
        )
        .unwrap();
        ensure_application_columns(&conn).unwrap();
        ensure_application_columns(&conn).unwrap();
        ensure_application_history(&conn).unwrap();
        set_application(&conn, "https://jobs.test/2", Some("offer"), None).unwrap();

        // A schema bump drops the cache, never `item_state` or the history.
        conn.pragma_update(None, "user_version", 0).unwrap();
        migrate(&conn).unwrap();
        ensure_application_columns(&conn).unwrap();
        ensure_application_history(&conn).unwrap();
        let apps = load_applications(&conn).unwrap();
        assert_eq!(apps[0].status.as_deref(), Some("offer"));
        assert_eq!(apps[0].history.len(), 1);
    }

    /// The statuses an application's history moved through, oldest first.
    fn steps(conn: &Connection, url: &str) -> Vec<Option<String>> {
        load_application(conn, url)
            .unwrap()
            .map(|a| a.history.into_iter().map(|e| e.status).collect())
            .unwrap_or_default()
    }

    #[test]
    fn every_change_of_status_is_recorded_once_at_the_instant_it_was_made() {
        let conn = mem();
        let url = "https://jobs.test/h";
        set_saved(&conn, url, true, None).unwrap();

        let applied = set_application(&conn, url, Some("applied"), None)
            .unwrap()
            .expect("a change of status is recorded");
        assert_eq!(applied.status.as_deref(), Some("applied"));
        assert!(!applied.backfilled);
        // The history's instant and the status's are one and the same.
        let app = load_application(&conn, url).unwrap().unwrap();
        assert_eq!(app.updated_at.as_deref(), Some(applied.at.as_str()));
        assert_eq!(app.history, vec![applied.clone()]);

        // A note, or the same status again, is not a step.
        assert!(
            set_application(&conn, url, Some("applied"), Some("sent via referral"))
                .unwrap()
                .is_none()
        );

        let scheduled = set_application(
            &conn,
            url,
            Some("interview_scheduled"),
            Some("sent via referral"),
        )
        .unwrap()
        .unwrap();
        assert!(scheduled.id > applied.id);
        assert!(scheduled.at >= applied.at);
        set_application(&conn, url, Some("rejected"), Some("sent via referral")).unwrap();
        assert_eq!(
            steps(&conn, url),
            [
                Some("applied"),
                Some("interview_scheduled"),
                Some("rejected")
            ]
            .map(|s| s.map(str::to_string))
        );

        // Back to "not applied" is a step too, and the record stays readable
        // even with no status or note left on the row.
        set_application(&conn, url, None, None).unwrap();
        let app = load_application(&conn, url).unwrap().unwrap();
        assert_eq!(app.status, None);
        assert_eq!(app.history.len(), 4);
        assert_eq!(app.history[3].status, None);
    }

    #[test]
    fn an_undo_takes_back_its_change_and_its_history_row() {
        let conn = mem();
        let url = "https://jobs.test/u";
        set_saved(&conn, url, true, None).unwrap();
        let applied = set_application(&conn, url, Some("applied"), Some("note"))
            .unwrap()
            .unwrap();
        let interviewed = set_application(&conn, url, Some("interviewed"), Some("note"))
            .unwrap()
            .unwrap();

        // Undoing the latest puts back the step before it, with its own date.
        undo_application_change(&conn, url, interviewed.id).unwrap();
        let app = load_application(&conn, url).unwrap().unwrap();
        assert_eq!(app.status.as_deref(), Some("applied"));
        assert_eq!(app.updated_at.as_deref(), Some(applied.at.as_str()));
        assert_eq!(app.history, vec![applied.clone()]);
        // The note is the reader's text, not part of the change.
        assert_eq!(app.note.as_deref(), Some("note"));

        // Undoing the first leaves the role saved and untracked.
        undo_application_change(&conn, url, applied.id).unwrap();
        let app = load_application(&conn, url).unwrap().unwrap();
        assert_eq!((app.status, app.updated_at), (None, None));
        assert!(app.history.is_empty());

        // Twice, or under another URL, is refused rather than guessed at.
        assert!(undo_application_change(&conn, url, applied.id).is_err());
        let offer = set_application(&conn, url, Some("offer"), None)
            .unwrap()
            .unwrap();
        assert!(undo_application_change(&conn, "https://jobs.test/other", offer.id).is_err());

        // An older change taken back after a newer one leaves the newer status.
        let accepted = set_application(&conn, url, Some("accepted"), None)
            .unwrap()
            .unwrap();
        undo_application_change(&conn, url, offer.id).unwrap();
        let app = load_application(&conn, url).unwrap().unwrap();
        assert_eq!(app.status.as_deref(), Some("accepted"));
        assert_eq!(app.updated_at.as_deref(), Some(accepted.at.as_str()));
        assert_eq!(app.history, vec![accepted]);
    }

    #[test]
    fn the_backfill_gives_an_application_tracked_before_history_one_dated_step() {
        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();
        ensure_application_columns(&conn).unwrap();
        // As the previous build left them: a status and the date it was set,
        // one tracked with no date, a note with no status, and a status on a
        // role that was since un-saved.
        conn.execute_batch(
            "INSERT INTO item_state (url, saved_at, app_status, app_updated_at, app_note) VALUES
                ('https://jobs.test/a', '2026-11-01T09:00:00+00:00', 'interviewing',
                 '2026-11-12T10:30:00+00:00', NULL),
                ('https://jobs.test/b', '2026-11-02T09:00:00+00:00', 'applied', NULL, NULL),
                ('https://jobs.test/c', '2026-11-03T09:00:00+00:00', NULL, NULL, 'ask Sam'),
                ('https://jobs.test/d', NULL, 'rejected', '2026-11-04T09:00:00+00:00', NULL);",
        )
        .unwrap();

        ensure_application_history(&conn).unwrap();
        // Idempotent: the next launch adds nothing.
        ensure_application_history(&conn).unwrap();

        let a = load_application(&conn, "https://jobs.test/a")
            .unwrap()
            .unwrap();
        assert_eq!(a.history.len(), 1);
        let step = &a.history[0];
        assert_eq!(step.status.as_deref(), Some("interviewing"));
        assert_eq!(step.at, "2026-11-12T10:30:00+00:00");
        assert!(step.backfilled);

        // No date of its own: the day it was saved is the best that is known.
        let b = load_application(&conn, "https://jobs.test/b")
            .unwrap()
            .unwrap();
        assert_eq!(b.history[0].at, "2026-11-02T09:00:00+00:00");

        // Nothing to say about a note, and the un-saved row keeps its step
        // for the day it is starred again.
        let c = load_application(&conn, "https://jobs.test/c")
            .unwrap()
            .unwrap();
        assert!(c.history.is_empty());
        let total: i64 = conn
            .query_row("SELECT COUNT(*) FROM application_history", [], |r| r.get(0))
            .unwrap();
        assert_eq!(total, 3);

        // A change after the backfill appends to it as a recorded step.
        let next = set_application(&conn, "https://jobs.test/a", Some("offer"), None)
            .unwrap()
            .unwrap();
        assert!(!next.backfilled);
        assert_eq!(
            steps(&conn, "https://jobs.test/a"),
            [Some("interviewing"), Some("offer")].map(|s| s.map(str::to_string))
        );
    }

    #[test]
    fn the_history_outlives_clear_data_and_a_resave_restores_the_status() {
        let conn = mem();
        let url = "https://jobs.test/kept";
        set_saved(&conn, url, true, None).unwrap();
        set_application(&conn, url, Some("applied"), None).unwrap();
        let last = set_application(&conn, url, Some("interviewed"), None)
            .unwrap()
            .unwrap();

        clear_data(&conn).unwrap();
        // The saved list is gone, as the button says…
        assert!(load_applications(&conn).unwrap().is_empty());

        // …and saving the role again finds where the application stood.
        set_saved(&conn, url, true, None).unwrap();
        let app = load_application(&conn, url).unwrap().unwrap();
        assert_eq!(app.status.as_deref(), Some("interviewed"));
        assert_eq!(app.updated_at.as_deref(), Some(last.at.as_str()));
        assert_eq!(app.history.len(), 2);

        // A status the reader set back to "not applied" is theirs, and an
        // un-save and re-save does not resurrect the one before it.
        set_application(&conn, url, None, None).unwrap();
        set_saved(&conn, url, false, None).unwrap();
        set_saved(&conn, url, true, None).unwrap();
        assert_eq!(load_application(&conn, url).unwrap().unwrap().status, None);

        // A role with no history is saved exactly as before.
        set_saved(&conn, "https://jobs.test/new", true, None).unwrap();
        assert!(load_application(&conn, "https://jobs.test/new")
            .unwrap()
            .is_none());
    }

    // --- description search ---

    fn detail(text: &str) -> JobDetail {
        JobDetail {
            description: Some(text.to_string()),
            status: DetailStatus::Ok,
            ..Default::default()
        }
    }

    fn found(conn: &Connection, term: &str) -> Vec<String> {
        let mut hits = search_details(conn, &[term.to_string()])
            .unwrap()
            .remove(term)
            .unwrap_or_default();
        hits.sort();
        hits
    }

    #[test]
    fn descriptions_are_searchable_and_stay_in_step_with_their_rows() {
        let mut conn = mem();
        save_details(
            &mut conn,
            &[
                (
                    "https://a.test/1".into(),
                    detail("We offer visa sponsorship."),
                ),
                (
                    "https://a.test/2".into(),
                    detail("Kubernetes on-call rotation"),
                ),
            ],
        )
        .unwrap();
        assert_eq!(found(&conn, "sponsor"), vec!["https://a.test/1"]);
        assert_eq!(found(&conn, "kubernetes"), vec!["https://a.test/2"]);

        // A re-fetch replaces the text rather than adding to it.
        save_details(
            &mut conn,
            &[(
                "https://a.test/1".into(),
                detail("No sponsorship here, sorry: relocation only."),
            )],
        )
        .unwrap();
        assert_eq!(found(&conn, "visa"), Vec::<String>::new());
        assert_eq!(found(&conn, "relocation"), vec!["https://a.test/1"]);

        // A failed re-fetch takes it out of the index, as it takes the row out of `ok`.
        let mut failed = detail("");
        failed.status = DetailStatus::Failed;
        save_details(&mut conn, &[("https://a.test/2".into(), failed)]).unwrap();
        assert_eq!(found(&conn, "kubernetes"), Vec::<String>::new());

        // And a deleted row goes with it — including through `clear_data`'s VACUUM.
        clear_data(&conn).unwrap();
        assert_eq!(found(&conn, "relocation"), Vec::<String>::new());
        save_details(
            &mut conn,
            &[("https://a.test/3".into(), detail("Rust and Tokio"))],
        )
        .unwrap();
        assert_eq!(found(&conn, "tokio"), vec!["https://a.test/3"]);
    }

    #[test]
    fn the_index_reads_in_what_was_fetched_before_it_existed() {
        let mut conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();
        save_details(
            &mut conn,
            &[(
                "https://a.test/old".into(),
                detail("Embedded firmware in C"),
            )],
        )
        .unwrap();
        ensure_text_index(&conn).unwrap();
        assert_eq!(found(&conn, "firmware"), vec!["https://a.test/old"]);
        // And building it again is a no-op, not a second copy.
        ensure_text_index(&conn).unwrap();
        assert_eq!(found(&conn, "firmware"), vec!["https://a.test/old"]);
    }

    #[test]
    fn two_letters_match_a_whole_word_not_a_prefix() {
        let mut conn = mem();
        save_details(
            &mut conn,
            &[
                ("https://a.test/ai".into(), detail("Applied AI team")),
                ("https://a.test/aid".into(), detail("Financial aid office")),
            ],
        )
        .unwrap();
        assert_eq!(found(&conn, "ai"), vec!["https://a.test/ai"]);
        assert_eq!(found(&conn, "fina"), vec!["https://a.test/aid"]);
    }

    #[test]
    fn terms_the_tokenizer_would_mangle_are_not_asked() {
        assert!(indexable_term("rust"));
        assert!(indexable_term("k8s"));
        assert!(!indexable_term("c++"));
        assert!(!indexable_term(".net"));
        assert!(!indexable_term("a"));
        let conn = mem();
        assert!(search_details(&conn, &["c++".into()]).unwrap().is_empty());
    }

    // --- résumés ---

    fn put(conn: &Connection, id: &str, name: &str) {
        save_resume(conn, id, name, "{}", "{}", "2026-08-24T00:00:00Z").unwrap();
    }

    #[test]
    fn round_trips_a_resume() {
        let conn = mem();
        save_resume(
            &conn,
            "r1",
            "Backend",
            "{\"a\":1}",
            "{\"b\":2}",
            "2026-08-24T00:00:00Z",
        )
        .unwrap();
        let got = load_resume(&conn, "r1").unwrap().expect("stored");
        assert_eq!(got.name, "Backend");
        assert_eq!(got.doc, "{\"a\":1}");
        assert_eq!(got.theme, "{\"b\":2}");
    }

    #[test]
    fn saving_the_same_id_updates_rather_than_duplicates() {
        let conn = mem();
        put(&conn, "r1", "First");
        put(&conn, "r1", "Renamed");
        assert_eq!(list_resumes(&conn).unwrap().len(), 1);
        assert_eq!(load_resume(&conn, "r1").unwrap().unwrap().name, "Renamed");
    }

    /// The picker has to open on something, so the first résumé saved becomes
    /// the default without anyone having to choose one.
    #[test]
    fn the_first_resume_becomes_the_default() {
        let conn = mem();
        put(&conn, "r1", "First");
        put(&conn, "r2", "Second");
        assert!(load_resume(&conn, "r1").unwrap().unwrap().is_default);
        assert!(!load_resume(&conn, "r2").unwrap().unwrap().is_default);
        assert_eq!(default_resume(&conn).unwrap().unwrap().id, "r1");
    }

    /// Updating must not silently hand the default flag to whoever saved last.
    #[test]
    fn saving_does_not_move_the_default() {
        let mut conn = mem();
        put(&conn, "r1", "First");
        put(&conn, "r2", "Second");
        set_default_resume(&mut conn, "r2").unwrap();
        put(&conn, "r1", "First edited");
        assert_eq!(default_resume(&conn).unwrap().unwrap().id, "r2");
    }

    #[test]
    fn setting_a_default_clears_the_previous_one() {
        let mut conn = mem();
        put(&conn, "r1", "First");
        put(&conn, "r2", "Second");
        set_default_resume(&mut conn, "r2").unwrap();
        let defaults: Vec<String> = list_resumes(&conn)
            .unwrap()
            .into_iter()
            .filter(|r| r.is_default)
            .map(|r| r.id)
            .collect();
        assert_eq!(defaults, vec!["r2".to_string()]);
    }

    /// A variant whose résumé is gone could never be applied to anything.
    #[test]
    fn deleting_a_resume_takes_its_variants_with_it() {
        let mut conn = mem();
        put(&conn, "r1", "First");
        save_variant(
            &conn,
            "https://x.test/1",
            "r1",
            "{}",
            "2026-08-24T00:00:00Z",
        )
        .unwrap();
        delete_resume(&mut conn, "r1").unwrap();
        assert!(load_resume(&conn, "r1").unwrap().is_none());
        assert!(load_variant(&conn, "https://x.test/1", "r1")
            .unwrap()
            .is_none());
    }

    /// Deleting the default must leave one behind, or the picker opens on
    /// nothing while résumés still exist.
    #[test]
    fn deleting_the_default_promotes_another() {
        let mut conn = mem();
        put(&conn, "r1", "First");
        put(&conn, "r2", "Second");
        delete_resume(&mut conn, "r1").unwrap();
        assert_eq!(default_resume(&conn).unwrap().unwrap().id, "r2");
        assert!(load_resume(&conn, "r2").unwrap().unwrap().is_default);
    }

    #[test]
    fn variants_are_per_posting_and_per_resume() {
        let conn = mem();
        put(&conn, "r1", "First");
        put(&conn, "r2", "Second");
        save_variant(&conn, "https://x.test/1", "r1", "{\"a\":1}", "t").unwrap();
        save_variant(&conn, "https://x.test/2", "r1", "{\"a\":2}", "t").unwrap();
        save_variant(&conn, "https://x.test/1", "r2", "{\"a\":3}", "t").unwrap();

        assert_eq!(
            load_variant(&conn, "https://x.test/1", "r1")
                .unwrap()
                .unwrap(),
            "{\"a\":1}"
        );
        assert_eq!(
            load_variant(&conn, "https://x.test/2", "r1")
                .unwrap()
                .unwrap(),
            "{\"a\":2}"
        );
        assert_eq!(
            load_variant(&conn, "https://x.test/1", "r2")
                .unwrap()
                .unwrap(),
            "{\"a\":3}"
        );
        assert!(load_variant(&conn, "https://x.test/3", "r1")
            .unwrap()
            .is_none());
    }

    #[test]
    fn saving_a_variant_twice_overwrites_it() {
        let conn = mem();
        put(&conn, "r1", "First");
        save_variant(&conn, "https://x.test/1", "r1", "{\"v\":1}", "t").unwrap();
        save_variant(&conn, "https://x.test/1", "r1", "{\"v\":2}", "t").unwrap();
        assert_eq!(
            load_variant(&conn, "https://x.test/1", "r1")
                .unwrap()
                .unwrap(),
            "{\"v\":2}"
        );
    }

    #[test]
    fn clearing_a_variant_leaves_the_resume() {
        let conn = mem();
        put(&conn, "r1", "First");
        save_variant(&conn, "https://x.test/1", "r1", "{}", "t").unwrap();
        delete_variant(&conn, "https://x.test/1", "r1").unwrap();
        assert!(load_variant(&conn, "https://x.test/1", "r1")
            .unwrap()
            .is_none());
        assert!(load_resume(&conn, "r1").unwrap().is_some());
    }

    /// `clear_data` empties the *feed cache*. A résumé is not cache — nothing
    /// anywhere could rebuild it — so it has to survive the button.
    #[test]
    fn clearing_data_keeps_resumes_and_variants() {
        let mut conn = mem();
        put(&conn, "r1", "First");
        save_variant(&conn, "https://x.test/1", "r1", "{}", "t").unwrap();
        save_items(
            &mut conn,
            &[Item::new(
                "Intern",
                "S",
                ItemType::Internship,
                "https://x.test/1",
            )],
        )
        .unwrap();

        clear_data(&conn).unwrap();

        assert_eq!(count_items(&conn).unwrap(), 0, "the cache should be empty");
        assert!(
            load_resume(&conn, "r1").unwrap().is_some(),
            "the résumé was deleted"
        );
        assert!(
            load_variant(&conn, "https://x.test/1", "r1")
                .unwrap()
                .is_some(),
            "the tailoring was deleted"
        );
    }

    /// The tables are `IF NOT EXISTS` and never dropped, so a bump that
    /// rebuilds the item cache must leave them untouched.
    #[test]
    fn resumes_survive_a_schema_bump() {
        let conn = mem();
        put(&conn, "r1", "First");
        save_variant(&conn, "https://x.test/1", "r1", "{}", "t").unwrap();

        // What `open` does on a version bump: run the migration again.
        conn.pragma_update(None, "user_version", 0).unwrap();
        migrate(&conn).unwrap();

        assert!(
            load_resume(&conn, "r1").unwrap().is_some(),
            "a schema bump dropped the résumé"
        );
        assert!(load_variant(&conn, "https://x.test/1", "r1")
            .unwrap()
            .is_some());
    }

    #[test]
    fn resumes_list_default_first() {
        let mut conn = mem();
        put(&conn, "r1", "First");
        put(&conn, "r2", "Second");
        set_default_resume(&mut conn, "r2").unwrap();
        let ids: Vec<String> = list_resumes(&conn)
            .unwrap()
            .into_iter()
            .map(|r| r.id)
            .collect();
        assert_eq!(ids.first().map(String::as_str), Some("r2"));
    }

    #[test]
    fn round_trips_items_with_tags() {
        let mut conn = mem();
        let mut it = Item::new(
            "Intern",
            "Simplify",
            ItemType::Internship,
            "https://x.test/1",
        );
        it.location_tags = vec!["Remote".into(), "Canada".into()];
        it.location = Some("Toronto, ON".into());

        save_items(&mut conn, &[it]).unwrap();
        let loaded = db_single(&conn);

        assert_eq!(loaded.title, "Intern");
        assert_eq!(loaded.item_type, ItemType::Internship);
        assert_eq!(loaded.location_tags, vec!["Remote", "Canada"]);
    }

    #[test]
    fn re_scraping_the_same_url_updates_in_place() {
        let mut conn = mem();
        let first = Item::new(
            "Intern",
            "Simplify",
            ItemType::Internship,
            "https://x.test/1",
        );
        let second = Item::new(
            "Intern",
            "Simplify",
            ItemType::Internship,
            "https://x.test/1",
        )
        .with_content("updated");

        save_items(&mut conn, &[first]).unwrap();
        save_items(&mut conn, &[second]).unwrap();

        let all = load_items(&conn).unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].content_text, "updated");
    }

    #[test]
    fn distinct_roles_sharing_a_title_are_all_kept() {
        // Pitt CSC titles every row "Internship at {company}", so uniqueness on
        // (title, source_platform) would silently drop every role but one.
        let mut conn = mem();
        let rows: Vec<Item> = (0..3)
            .map(|i| {
                Item::new(
                    "Internship at Acme",
                    "Pitt CSC Repo",
                    ItemType::Internship,
                    format!("https://acme.test/apply/{i}"),
                )
            })
            .collect();

        save_items(&mut conn, &rows).unwrap();
        assert_eq!(load_items(&conn).unwrap().len(), 3);
    }

    #[test]
    fn one_item_and_its_detail_read_back_like_the_whole_cache() {
        // What the detail pane does. The list payload carries no description,
        // so this pair is the only path by which one ever reaches the screen —
        // and `load_detail` has to agree with `load_details`, which is what
        // ranking reads.
        let mut conn = mem();
        let item = Item::new("Intern", "S", ItemType::Internship, "https://x.test/1");
        let other = Item::new("Other", "S", ItemType::Internship, "https://x.test/2");
        save_items(&mut conn, &[item.clone(), other]).unwrap();

        let mut detail = JobDetail::with_status(DetailStatus::Ok);
        detail.description = Some("We build data pipelines.".into());
        detail.requirements = Some("Rust\nPostgres".into());
        detail.closes_at = parse_rfc3339("2026-09-01T00:00:00Z");
        save_details(&mut conn, &[(item.url.clone(), detail)]).unwrap();

        let mut one = vec![load_item(&conn, &item.url).unwrap().expect("cached")];
        assert_eq!(one[0].title, "Intern");

        let single = load_detail(&conn, &item.url).unwrap().expect("detail");
        let all = load_details(&conn).unwrap();
        assert_eq!(single.description, all[&item.url].description);
        assert_eq!(single.requirements, all[&item.url].requirements);
        assert_eq!(single.closes_at, all[&item.url].closes_at);

        attach_details(
            &mut one,
            &std::iter::once((item.url.clone(), single)).collect(),
        );
        assert_eq!(one[0].requirements.as_deref(), Some("Rust\nPostgres"));
        assert!(one[0].closes_at.is_some());

        // A posting with no fetched row, and one the cache never had.
        assert!(load_detail(&conn, "https://x.test/2").unwrap().is_none());
        assert!(load_item(&conn, "https://x.test/gone").unwrap().is_none());
    }

    #[test]
    fn counts_agree_with_the_rows_they_replace() {
        // `feed_status` counts in SQL now instead of materialising 18,240
        // items to call `.len()` on them. The two must not drift.
        let mut conn = mem();
        let rows: Vec<Item> = ["Simplify", "Simplify", "Luma"]
            .iter()
            .enumerate()
            .map(|(i, source)| {
                Item::new(
                    "x",
                    *source,
                    ItemType::Article,
                    format!("https://x.test/{i}"),
                )
            })
            .collect();
        save_items(&mut conn, &rows).unwrap();
        set_saved(&conn, "https://x.test/0", true, Some(&rows[0])).unwrap();
        set_dismissed(&conn, "https://x.test/1", true).unwrap();
        mark_seen(&conn, "https://x.test/2").unwrap();

        let items = load_items(&conn).unwrap();
        let states = load_states(&conn).unwrap();
        assert_eq!(count_items(&conn).unwrap(), items.len());
        assert_eq!(
            state_counts(&conn).unwrap(),
            (states.saved.len(), states.dismissed.len())
        );

        let counts = source_counts(&conn).unwrap();
        assert_eq!(counts["Simplify"], 2);
        assert_eq!(counts["Luma"], 1);
        assert_eq!(distinct_sources(&conn).unwrap(), ["Luma", "Simplify"]);
    }

    #[test]
    fn settings_read_write() {
        let conn = mem();
        assert_eq!(get_setting(&conn, "major").unwrap(), None);
        set_setting(&conn, "major", "Software Engineering").unwrap();
        set_setting(&conn, "major", "General").unwrap();
        assert_eq!(
            get_setting(&conn, "major").unwrap().as_deref(),
            Some("General")
        );
    }

    // --- retention ---
    //
    // The sweep decides what the cache keeps, and its failure modes are
    // silent: a rule that deletes too much empties a feed without an error,
    // and one that deletes too little only shows as a file that never shrinks.
    // Each rule below is pinned from the side that would hurt.

    use chrono::Duration;

    fn job(title: &str, source: &str, company: &str) -> Item {
        Item::new(
            title,
            source,
            ItemType::Job,
            format!("https://x.test/{title}"),
        )
        .with_company(company)
    }

    fn event(title: &str, source: &str) -> Item {
        Item::new(
            title,
            source,
            ItemType::Event,
            format!("https://x.test/{title}"),
        )
    }

    fn board(source: &str, company: &str) -> Scope {
        Scope {
            source: source.into(),
            company: Some(company.into()),
        }
    }

    fn whole(source: &str) -> Scope {
        Scope {
            source: source.into(),
            company: None,
        }
    }

    /// One scrape the way `persist` runs it: stamp what came back, then sweep
    /// with the scopes that vouched for themselves.
    fn scrape(
        conn: &mut Connection,
        at: DateTime<Utc>,
        returned: &[Item],
        alive: &[Scope],
    ) -> SweepStats {
        save_items_at(conn, returned, at).unwrap();
        let alive: HashSet<Scope> = alive.iter().cloned().collect();
        sweep(conn, at, at, &alive, &["Luma"], &Retention::default()).unwrap()
    }

    fn titles(conn: &Connection) -> Vec<String> {
        let mut all: Vec<String> = load_items(conn)
            .unwrap()
            .into_iter()
            .map(|i| i.title)
            .collect();
        all.sort();
        all
    }

    #[test]
    fn a_posting_its_board_stops_listing_goes_after_three_misses_a_day_apart() {
        let mut conn = mem();
        let t0 = Utc::now();
        let (a, b) = (
            job("a", "Greenhouse", "Acme"),
            job("b", "Greenhouse", "Acme"),
        );
        let acme = [board("Greenhouse", "Acme")];
        scrape(&mut conn, t0, &[a, b.clone()], &acme);

        for n in 1..=2 {
            scrape(
                &mut conn,
                t0 + Duration::hours(25 * n),
                std::slice::from_ref(&b),
                &acme,
            );
            assert_eq!(titles(&conn), ["a", "b"], "dropped after only {n} miss(es)");
        }
        let stats = scrape(&mut conn, t0 + Duration::hours(75), &[b], &acme);
        assert_eq!(stats.vanished, 1);
        assert_eq!(titles(&conn), ["b"]);
    }

    /// Without the time guard, three presses of Refresh would spend the whole
    /// grace period in a minute.
    #[test]
    fn refreshing_repeatedly_cannot_spend_the_grace() {
        let mut conn = mem();
        let t0 = Utc::now();
        let (a, b) = (
            job("a", "Greenhouse", "Acme"),
            job("b", "Greenhouse", "Acme"),
        );
        let acme = [board("Greenhouse", "Acme")];
        scrape(&mut conn, t0, &[a, b.clone()], &acme);

        for n in 1..=4 {
            scrape(
                &mut conn,
                t0 + Duration::minutes(n),
                std::slice::from_ref(&b),
                &acme,
            );
        }
        assert_eq!(titles(&conn), ["a", "b"], "four quick refreshes dropped it");

        // Once a day has genuinely passed, the misses already banked count.
        scrape(&mut conn, t0 + Duration::hours(25), &[b], &acme);
        assert_eq!(titles(&conn), ["b"]);
    }

    /// The board that errored contributed nothing, which looks identical to a
    /// board that took every posting down. Only a scope that answered may
    /// accuse its rows of having gone.
    #[test]
    fn a_board_that_never_answered_keeps_its_rows() {
        let mut conn = mem();
        let t0 = Utc::now();
        let (a, other) = (
            job("a", "Greenhouse", "Acme"),
            job("o", "Greenhouse", "Other"),
        );
        scrape(
            &mut conn,
            t0,
            &[a, other.clone()],
            &[board("Greenhouse", "Acme"), board("Greenhouse", "Other")],
        );

        for n in 1..=6 {
            // Acme's board failed: only Other answered, so only Other is alive.
            let stats = scrape(
                &mut conn,
                t0 + Duration::hours(25 * n),
                std::slice::from_ref(&other),
                &[board("Greenhouse", "Other")],
            );
            assert_eq!(stats.vanished, 0);
        }
        assert_eq!(titles(&conn), ["a", "o"]);
    }

    #[test]
    fn a_whole_source_scope_covers_every_employer_under_it() {
        let mut conn = mem();
        let t0 = Utc::now();
        let (x, y) = (
            job("x", "Simplify", "X Corp"),
            job("y", "Simplify", "Y Corp"),
        );
        scrape(&mut conn, t0, &[x.clone(), y], &[whole("Simplify")]);

        for n in 1..=3 {
            scrape(
                &mut conn,
                t0 + Duration::hours(25 * n),
                std::slice::from_ref(&x),
                &[whole("Simplify")],
            );
        }
        assert_eq!(titles(&conn), ["x"]);
    }

    /// The reason the sweep exists: a role open for ninety days is the one
    /// still hiring, and used to be deleted for its date.
    #[test]
    fn age_alone_never_removes_an_opportunity() {
        let mut conn = mem();
        let now = Utc::now();
        let old = job("old", "Greenhouse", "Acme").with_timestamp(now - Duration::days(90));
        scrape(&mut conn, now, &[old], &[board("Greenhouse", "Acme")]);
        assert_eq!(titles(&conn), ["old"]);
    }

    #[test]
    fn an_opportunity_goes_a_week_after_its_deadline_not_before() {
        let mut conn = mem();
        let now = Utc::now();
        let at = |days: i64| Some(now + Duration::days(days));
        let rows = [
            job("closed", "Greenhouse", "Acme").with_closes_at(at(-8)),
            job("grace", "Greenhouse", "Acme").with_closes_at(at(-3)),
            job("open", "Greenhouse", "Acme").with_closes_at(at(3)),
            job("unknown", "Greenhouse", "Acme"),
        ];
        let stats = scrape(&mut conn, now, &rows, &[board("Greenhouse", "Acme")]);
        assert_eq!(stats.closed, 1);
        assert_eq!(titles(&conn), ["grace", "open", "unknown"]);
    }

    /// Most deadlines are found by the detail pass and never reach the `items`
    /// row, so a sweep that read only that column would keep every one of them.
    #[test]
    fn a_deadline_found_by_the_detail_pass_counts() {
        let mut conn = mem();
        let now = Utc::now();
        let late = job("late", "Workday", "Bank");
        let url = late.url.clone();
        scrape(&mut conn, now, &[late], &[]);

        let mut detail = JobDetail::with_status(DetailStatus::Ok);
        detail.closes_at = Some(now - Duration::days(10));
        save_details(&mut conn, &[(url, detail)]).unwrap();

        let stats = scrape(&mut conn, now, &[], &[]);
        assert_eq!(stats.closed, 1);
        assert!(titles(&conn).is_empty());
    }

    /// Devpost stamps an event with the day it *opened*, which used to be
    /// pruned on the day it was saved. Luma stamps the day it *starts*.
    #[test]
    fn an_event_ends_with_its_deadline_or_its_start_never_its_announcement() {
        let mut conn = mem();
        let now = Utc::now();
        let long_ago = now - Duration::days(90);
        let rows = [
            event("hack-open", "Devpost")
                .with_timestamp(long_ago)
                .with_closes_at(Some(now + Duration::days(10))),
            event("hack-over", "Devpost")
                .with_timestamp(long_ago)
                .with_closes_at(Some(now - Duration::days(2))),
            event("hack-nodate", "Devpost").with_timestamp(long_ago),
            event("luma-past", "Luma").with_timestamp(now - Duration::days(2)),
            event("luma-soon", "Luma").with_timestamp(now + Duration::days(3)),
        ];
        let stats = scrape(&mut conn, now, &rows, &[]);
        assert_eq!(stats.ended, 2);
        assert_eq!(titles(&conn), ["hack-nodate", "hack-open", "luma-soon"]);
    }

    #[test]
    fn news_is_the_only_thing_that_ages_out_by_date() {
        let mut conn = mem();
        let now = Utc::now();
        let article = |t: &str, days: i64| {
            Item::new(t, "S", ItemType::Article, format!("https://x.test/{t}"))
                .with_timestamp(now - Duration::days(days))
        };
        let stats = scrape(
            &mut conn,
            now,
            &[
                article("fresh", 1),
                article("recent", 59),
                article("stale", 90),
            ],
            &[],
        );
        assert_eq!(stats.articles, 1);
        assert_eq!(titles(&conn), ["fresh", "recent"]);
    }

    /// The ceiling on silence: whatever else is true of a row, three weeks
    /// unseen by anything is a row nobody is offering any more.
    #[test]
    fn a_row_no_scrape_has_seen_for_three_weeks_goes() {
        let mut conn = mem();
        let now = Utc::now();
        save_items_at(
            &mut conn,
            &[job("gone", "Workday", "Bank")],
            now - Duration::days(22),
        )
        .unwrap();
        save_items_at(
            &mut conn,
            &[job("kept", "Workday", "Bank")],
            now - Duration::days(20),
        )
        .unwrap();

        let stats = scrape(&mut conn, now, &[], &[]);
        assert_eq!(stats.stale, 1);
        assert_eq!(titles(&conn), ["kept"]);
    }

    #[test]
    fn seeing_a_posting_again_clears_its_misses() {
        let mut conn = mem();
        let t0 = Utc::now();
        let (a, b) = (
            job("a", "Greenhouse", "Acme"),
            job("b", "Greenhouse", "Acme"),
        );
        let acme = [board("Greenhouse", "Acme")];
        scrape(&mut conn, t0, &[a.clone(), b.clone()], &acme);
        scrape(
            &mut conn,
            t0 + Duration::hours(25),
            std::slice::from_ref(&b),
            &acme,
        );
        scrape(
            &mut conn,
            t0 + Duration::hours(50),
            std::slice::from_ref(&b),
            &acme,
        );
        // Back before the third miss: the count starts over.
        scrape(
            &mut conn,
            t0 + Duration::hours(75),
            &[a.clone(), b.clone()],
            &acme,
        );
        scrape(
            &mut conn,
            t0 + Duration::hours(100),
            std::slice::from_ref(&b),
            &acme,
        );
        scrape(&mut conn, t0 + Duration::hours(125), &[b], &acme);
        assert_eq!(titles(&conn), ["a", "b"]);
    }

    // --- migration ---

    #[test]
    fn an_upgrade_counts_as_onboarded_and_a_first_launch_does_not() {
        let fresh = mem();
        assert_eq!(
            get_setting(&fresh, ONBOARDED_KEY).unwrap(),
            None,
            "a first launch has to be asked before anything is fetched"
        );

        // A store as the previous build left it.
        let old = Connection::open_in_memory().unwrap();
        migrate(&old).unwrap();
        old.pragma_update(None, "user_version", 8).unwrap();
        migrate(&old).unwrap();
        assert!(
            get_setting(&old, ONBOARDED_KEY).unwrap().is_some(),
            "an upgrade would be locked out of its own feed"
        );
    }

    #[test]
    fn a_bump_requeues_job_bank_postings_that_never_found_a_deadline() {
        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();
        conn.pragma_update(None, "user_version", 8).unwrap();
        conn.execute_batch(
            "INSERT INTO job_details (url, status, fetched_at, closes_at) VALUES
                ('https://www.jobbank.gc.ca/jobsearch/jobposting/1', 'ok', 't', NULL),
                ('https://www.jobbank.gc.ca/jobsearch/jobposting/2', 'ok', 't', '2030-01-01T00:00:00+00:00'),
                ('https://boards.example.com/3', 'ok', 't', NULL);",
        )
        .unwrap();

        migrate(&conn).unwrap();

        let kept = urls_with_details(&conn).unwrap();
        assert!(!kept.contains("https://www.jobbank.gc.ca/jobsearch/jobposting/1"));
        assert!(kept.contains("https://www.jobbank.gc.ca/jobsearch/jobposting/2"));
        assert!(
            kept.contains("https://boards.example.com/3"),
            "only Job Bank is known to have lost its deadline to the old parser"
        );
    }

    // --- run ledger ---

    fn run(source: &str, ok: Option<DateTime<Utc>>, error: Option<&str>) -> SourceRun {
        SourceRun {
            source: source.into(),
            category: "opportunities".into(),
            last_run_at: Utc::now(),
            ok: ok.is_some(),
            last_ok_at: ok,
            last_count: if ok.is_some() { 900 } else { 0 },
            last_error: error.map(String::from),
        }
    }

    #[test]
    fn a_failing_run_records_the_error_and_keeps_the_last_success() {
        let mut conn = mem();
        let worked = Utc::now() - Duration::hours(3);
        record_runs(&mut conn, &[run("Greenhouse", Some(worked), None)]).unwrap();
        record_runs(&mut conn, &[run("Greenhouse", None, Some("timed out"))]).unwrap();

        let runs = load_source_runs(&conn).unwrap();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].last_error.as_deref(), Some("timed out"));
        assert_eq!(
            runs[0].last_ok_at.map(|d| d.timestamp()),
            Some(worked.timestamp()),
            "the failure erased when it last worked"
        );
    }

    // --- purging what the reader switched off ---

    fn all_wanted() -> Wanted {
        Wanted {
            internships: true,
            jobs: true,
            news: true,
            events: true,
        }
    }

    /// One of everything, so a purge can be read off the titles that remain.
    fn one_of_each(conn: &mut Connection) {
        let mut intern_by_title = job("intern-by-title", "Greenhouse", "Acme");
        intern_by_title.seniority = Some("Intern".into());
        let rows = [
            Item::new(
                "listed-intern",
                "Simplify",
                ItemType::Internship,
                "https://x.test/1",
            ),
            intern_by_title,
            job("plain-job", "Greenhouse", "Acme"),
            Item::new(
                "story",
                "Hacker News",
                ItemType::Article,
                "https://x.test/2",
            ),
            event("meetup", "Luma"),
        ];
        save_items(conn, &rows).unwrap();
    }

    #[test]
    fn switching_internships_off_takes_both_kinds_of_intern_and_leaves_jobs() {
        let mut conn = mem();
        one_of_each(&mut conn);
        let wanted = Wanted {
            internships: false,
            ..all_wanted()
        };
        purge_unwanted(&conn, wanted, &[]).unwrap();
        assert_eq!(titles(&conn), ["meetup", "plain-job", "story"]);
    }

    #[test]
    fn switching_jobs_off_leaves_every_internship() {
        let mut conn = mem();
        one_of_each(&mut conn);
        let wanted = Wanted {
            jobs: false,
            ..all_wanted()
        };
        purge_unwanted(&conn, wanted, &[]).unwrap();
        assert_eq!(
            titles(&conn),
            ["intern-by-title", "listed-intern", "meetup", "story"]
        );
    }

    #[test]
    fn switching_news_and_events_off_leaves_the_roles() {
        let mut conn = mem();
        one_of_each(&mut conn);
        let wanted = Wanted {
            news: false,
            events: false,
            ..all_wanted()
        };
        purge_unwanted(&conn, wanted, &[]).unwrap();
        assert_eq!(
            titles(&conn),
            ["intern-by-title", "listed-intern", "plain-job"]
        );
    }

    #[test]
    fn a_switched_off_source_loses_its_rows_and_nothing_else_does() {
        let mut conn = mem();
        one_of_each(&mut conn);
        let removed = purge_unwanted(&conn, all_wanted(), &["Luma".to_string()]).unwrap();
        assert_eq!(removed, 1);
        assert_eq!(
            titles(&conn),
            ["intern-by-title", "listed-intern", "plain-job", "story"]
        );
    }

    #[test]
    fn purging_with_everything_wanted_removes_nothing() {
        let mut conn = mem();
        one_of_each(&mut conn);
        assert_eq!(purge_unwanted(&conn, all_wanted(), &[]).unwrap(), 0);
        assert_eq!(titles(&conn).len(), 5);
    }

    #[test]
    fn forgetting_a_run_makes_the_source_due_and_clearing_data_forgets_all() {
        let mut conn = mem();
        let now = Some(Utc::now());
        record_runs(
            &mut conn,
            &[run("Greenhouse", now, None), run("Lever", now, None)],
        )
        .unwrap();

        assert_eq!(
            forget_source_runs(&conn, &["Lever".to_string()]).unwrap(),
            1
        );
        assert_eq!(load_source_runs(&conn).unwrap().len(), 1);

        clear_data(&conn).unwrap();
        assert!(
            load_source_runs(&conn).unwrap().is_empty(),
            "an emptied cache would read as freshly scraped"
        );
    }

    fn db_single(conn: &Connection) -> Item {
        load_items(conn).unwrap().into_iter().next().unwrap()
    }

    // --- storage footprint ---
    //
    // These need a real file. Everything above runs in memory, where a page
    // count is not a thing you can shrink and `VACUUM` has nothing to rewrite.

    /// A path in the temp directory that no other test is using, and the guard
    /// that removes it and the two files SQLite puts beside it.
    struct TempDb(std::path::PathBuf);

    impl TempDb {
        fn new(tag: &str) -> Self {
            let unique = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            Self(std::env::temp_dir().join(format!("antifomo-{tag}-{unique}.db")))
        }

        fn size(&self) -> u64 {
            std::fs::metadata(&self.0).map(|m| m.len()).unwrap_or(0)
        }
    }

    impl Drop for TempDb {
        fn drop(&mut self) {
            for suffix in ["", "-wal", "-shm"] {
                let _ = std::fs::remove_file(format!("{}{suffix}", self.0.display()));
            }
        }
    }

    // --- ownership of a posting two sources both list ---

    fn dual(source: &str, title: &str) -> Item {
        Item::new(title, source, ItemType::Job, "https://acme.test/dual").with_company("Acme")
    }

    fn owner(conn: &Connection) -> (String, String) {
        let item = load_items(conn).unwrap().remove(0);
        (item.source_platform, item.title)
    }

    #[test]
    fn the_owner_of_a_shared_posting_does_not_depend_on_arrival_order() {
        let order = ["Simplify", "Greenhouse"];
        let run = Utc::now();
        for batches in [
            [("Simplify", "from list"), ("Greenhouse", "from board")],
            [("Greenhouse", "from board"), ("Simplify", "from list")],
        ] {
            let mut conn = mem();
            for (source, title) in batches {
                save_items_ranked(&mut conn, &[dual(source, title)], run, &order).unwrap();
            }
            assert_eq!(owner(&conn), ("Simplify".into(), "from list".into()));
        }
    }

    #[test]
    fn a_later_copy_still_lends_the_deadline_it_alone_knows() {
        let order = ["Simplify", "Greenhouse"];
        let run = Utc::now();
        let closes = run + chrono::Duration::days(4);
        let mut conn = mem();
        save_items_ranked(&mut conn, &[dual("Simplify", "from list")], run, &order).unwrap();
        let board = dual("Greenhouse", "from board").with_closes_at(Some(closes));
        save_items_ranked(&mut conn, &[board], run, &order).unwrap();
        let kept = load_items(&conn).unwrap().remove(0);
        assert_eq!(kept.source_platform, "Simplify");
        assert!(kept.closes_at.is_some());
    }

    #[test]
    fn a_new_run_hands_ownership_to_whoever_still_lists_it() {
        let order = ["Simplify", "Greenhouse"];
        let first = Utc::now() - chrono::Duration::days(2);
        let mut conn = mem();
        save_items_ranked(&mut conn, &[dual("Simplify", "from list")], first, &order).unwrap();
        // Simplify dropped it; the employer's board still has it.
        save_items_ranked(
            &mut conn,
            &[dual("Greenhouse", "from board")],
            Utc::now(),
            &order,
        )
        .unwrap();
        assert_eq!(owner(&conn), ("Greenhouse".into(), "from board".into()));
    }

    /// Bulk enough to span many pages, and old enough for the sweep to take.
    /// News, because it is the one kind that goes for its date alone.
    fn stale_items(n: usize) -> Vec<Item> {
        (0..n)
            .map(|i| {
                Item::new(
                    format!("Story {i}"),
                    "S",
                    ItemType::Article,
                    format!("https://x.test/{i}"),
                )
                .with_timestamp(Utc::now() - chrono::Duration::days(90))
                .with_content("filler ".repeat(200))
            })
            .collect()
    }

    #[test]
    fn a_fresh_store_opens_in_incremental_auto_vacuum() {
        let path = TempDb::new("fresh");
        let conn = open(&path.0).unwrap();

        let mode: i32 = conn
            .pragma_query_value(None, "auto_vacuum", |r| r.get(0))
            .unwrap();
        assert_eq!(mode, INCREMENTAL_AUTO_VACUUM);

        // Without this the WAL keeps whatever width the largest refresh gave it.
        let limit: i64 = conn
            .pragma_query_value(None, "journal_size_limit", |r| r.get(0))
            .unwrap();
        assert_eq!(limit, 4_194_304);
    }

    #[test]
    fn pruning_hands_the_pages_back_to_the_disk() {
        let path = TempDb::new("reclaim");
        let mut conn = open(&path.0).unwrap();

        save_items(&mut conn, &stale_items(2_000)).unwrap();
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")
            .unwrap();
        let full = path.size();

        let now = Utc::now();
        sweep(
            &mut conn,
            now,
            now,
            &HashSet::new(),
            &[],
            &Retention::default(),
        )
        .unwrap();
        incremental_vacuum(&conn).unwrap();
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")
            .unwrap();

        // Nothing may be left on the freelist: a partial reclaim is the exact
        // failure this test exists for, and it is invisible in the row counts.
        let freelist: i64 = conn
            .pragma_query_value(None, "freelist_count", |r| r.get(0))
            .unwrap();
        assert_eq!(freelist, 0, "the freelist was not fully returned");

        // The point of the whole exercise: a delete alone leaves the file at
        // its high-water mark, and this is what makes it actually get smaller.
        assert!(load_items(&conn).unwrap().is_empty());
        assert!(
            path.size() < full / 2,
            "expected the file to shrink, {full} -> {}",
            path.size()
        );
    }

    #[test]
    fn an_existing_store_is_converted_without_losing_what_matters() {
        let path = TempDb::new("convert");

        // A store as it was written before any of this: the default
        // auto_vacuum of `NONE`, and a résumé in it that must survive.
        {
            let conn = Connection::open(&path.0).unwrap();
            migrate(&conn).unwrap();
            put(&conn, "r1", "Backend");
            // By hand: `set_saved` reads the tracker's columns, which a store
            // this old does not have until `open` adds them.
            conn.execute(
                "INSERT INTO item_state (url, saved_at) VALUES ('https://x.test/keep', 't')",
                [],
            )
            .unwrap();
            let mode: i32 = conn
                .pragma_query_value(None, "auto_vacuum", |r| r.get(0))
                .unwrap();
            assert_eq!(mode, 0, "the fixture is only meaningful unconverted");
        }

        let conn = open(&path.0).unwrap();

        let mode: i32 = conn
            .pragma_query_value(None, "auto_vacuum", |r| r.get(0))
            .unwrap();
        assert_eq!(mode, INCREMENTAL_AUTO_VACUUM);
        assert_eq!(load_resume(&conn, "r1").unwrap().unwrap().name, "Backend");
        assert!(load_states(&conn)
            .unwrap()
            .saved
            .contains("https://x.test/keep"));
    }

    // --- item state ---

    #[test]
    fn saved_and_seen_flags_round_trip() {
        let conn = mem();
        set_saved(&conn, "https://x.test/1", true, None).unwrap();
        mark_seen(&conn, "https://x.test/1").unwrap();
        mark_seen(&conn, "https://x.test/2").unwrap();

        let states = load_states(&conn).unwrap();
        assert!(states.saved.contains("https://x.test/1"));
        assert!(states.seen.contains("https://x.test/1"));
        assert!(states.seen.contains("https://x.test/2"));
        assert!(!states.saved.contains("https://x.test/2"));
        assert!(states.dismissed.is_empty());
    }

    #[test]
    fn unsaving_clears_only_the_saved_flag() {
        let conn = mem();
        let it = Item::new("Intern", "S", ItemType::Internship, "https://x.test/1");
        set_saved(&conn, &it.url, true, Some(&it)).unwrap();
        mark_seen(&conn, &it.url).unwrap();
        set_saved(&conn, &it.url, false, None).unwrap();

        let states = load_states(&conn).unwrap();
        assert!(states.saved.is_empty());
        assert!(states.seen.contains("https://x.test/1"));
    }

    #[test]
    fn a_saved_item_outlives_the_pruned_cache() {
        // The whole reason `snapshot` exists: star something, let the items
        // cache drop it, and the saved list must still render it.
        let mut conn = mem();
        let it = Item::new(
            "Intern",
            "Simplify",
            ItemType::Internship,
            "https://x.test/1",
        )
        .with_content("Toronto, ON");
        save_items(&mut conn, std::slice::from_ref(&it)).unwrap();
        set_saved(&conn, &it.url, true, Some(&it)).unwrap();

        conn.execute("DELETE FROM items", []).unwrap();

        let saved = load_saved(&conn).unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].title, "Intern");
        assert_eq!(saved[0].content_text, "Toronto, ON");
        assert!(saved[0].saved);
    }

    #[test]
    fn saved_list_is_newest_star_first() {
        let conn = mem();
        for i in 0..3 {
            let it = Item::new(
                format!("item-{i}"),
                "S",
                ItemType::Article,
                format!("https://x.test/{i}"),
            );
            set_saved(&conn, &it.url, true, Some(&it)).unwrap();
            // saved_at is an RFC3339 string; without a gap the ORDER BY is a coin flip.
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let saved = load_saved(&conn).unwrap();
        assert_eq!(saved[0].title, "item-2");
        assert_eq!(saved[2].title, "item-0");
    }

    #[test]
    fn annotate_stamps_flags_onto_matching_urls() {
        let conn = mem();
        set_saved(&conn, "https://x.test/1", true, None).unwrap();
        mark_seen(&conn, "https://x.test/2").unwrap();
        let states = load_states(&conn).unwrap();

        let mut items = vec![
            Item::new("a", "S", ItemType::Article, "https://x.test/1"),
            Item::new("b", "S", ItemType::Article, "https://x.test/2"),
            Item::new("c", "S", ItemType::Article, "https://x.test/3"),
        ];
        annotate(&mut items, &states);

        assert!(items[0].saved && !items[0].seen);
        assert!(!items[1].saved && items[1].seen);
        assert!(!items[2].saved && !items[2].seen);
    }

    #[test]
    fn clear_dismissed_unhides_everything() {
        let conn = mem();
        set_dismissed(&conn, "https://x.test/1", true).unwrap();
        set_dismissed(&conn, "https://x.test/2", true).unwrap();
        assert_eq!(load_states(&conn).unwrap().dismissed.len(), 2);

        clear_dismissed(&conn).unwrap();
        assert!(load_states(&conn).unwrap().dismissed.is_empty());
    }

    #[test]
    fn pruning_orphan_states_spares_saved_rows() {
        let mut conn = mem();
        let cached = Item::new("cached", "S", ItemType::Article, "https://x.test/live");
        save_items(&mut conn, std::slice::from_ref(&cached)).unwrap();

        mark_seen(&conn, &cached.url).unwrap(); // seen + still cached  → kept
        mark_seen(&conn, "https://x.test/gone").unwrap(); // seen + uncached  → dropped
        let starred = Item::new("starred", "S", ItemType::Article, "https://x.test/star");
        set_saved(&conn, &starred.url, true, Some(&starred)).unwrap(); // saved + uncached → kept

        prune_orphan_states(&conn).unwrap();

        let states = load_states(&conn).unwrap();
        assert!(states.seen.contains("https://x.test/live"));
        assert!(!states.seen.contains("https://x.test/gone"));
        assert!(states.saved.contains("https://x.test/star"));
    }

    #[test]
    fn a_schema_bump_keeps_fetched_descriptions_and_clears_the_misses() {
        let mut conn = mem();
        let rows = [
            ("https://x.test/served", DetailStatus::Ok),
            ("https://x.test/unsupported", DetailStatus::Unsupported),
            ("https://x.test/failed", DetailStatus::Failed),
            ("https://x.test/empty", DetailStatus::Empty),
        ]
        .map(|(url, status)| {
            let mut detail = JobDetail::with_status(status);
            detail.requirements = Some("Rust".into());
            (url.to_string(), detail)
        });
        save_details(&mut conn, &rows).unwrap();

        conn.pragma_update(None, "user_version", 0).unwrap();
        migrate(&conn).unwrap();

        // The three misses are what a newly added handler exists to serve, so
        // they go back on the queue; the one that worked is kept.
        let kept: Vec<_> = load_details(&conn).unwrap().into_keys().collect();
        assert_eq!(kept, ["https://x.test/served"]);
    }

    #[test]
    fn clear_data_wipes_the_store_but_not_the_profile() {
        let mut conn = mem();
        let item = Item::new("Intern", "S", ItemType::Internship, "https://x.test/1");
        save_items(&mut conn, std::slice::from_ref(&item)).unwrap();
        set_saved(&conn, &item.url, true, Some(&item)).unwrap();
        set_dismissed(&conn, "https://x.test/2", true).unwrap();
        save_details(
            &mut conn,
            &[(item.url.clone(), JobDetail::with_status(DetailStatus::Ok))],
        )
        .unwrap();
        set_setting(&conn, "skills", r#"["Rust"]"#).unwrap();
        set_setting(&conn, "last_refresh", "2026-01-01T00:00:00Z").unwrap();

        clear_data(&conn).unwrap();

        assert!(load_items(&conn).unwrap().is_empty());
        assert!(load_saved(&conn).unwrap().is_empty());
        assert!(load_details(&conn).unwrap().is_empty());
        let states = load_states(&conn).unwrap();
        assert!(states.saved.is_empty() && states.dismissed.is_empty());
        // The profile stays; the cache's own timestamp does not.
        assert_eq!(
            get_setting(&conn, "skills").unwrap().as_deref(),
            Some(r#"["Rust"]"#)
        );
        assert!(get_setting(&conn, "last_refresh").unwrap().is_none());
    }

    #[test]
    fn item_state_survives_a_schema_bump() {
        // `items` is dropped and rebuilt on migrate; user actions must not be.
        let conn = mem();
        set_saved(&conn, "https://x.test/1", true, None).unwrap();

        conn.pragma_update(None, "user_version", 0).unwrap();
        migrate(&conn).unwrap();

        assert!(load_states(&conn)
            .unwrap()
            .saved
            .contains("https://x.test/1"));
    }
}
