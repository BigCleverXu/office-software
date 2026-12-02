use crate::db::Db;
use crate::models::*;
use crate::state::AppState;
use std::sync::Arc;
use tauri::{AppHandle, Emitter, State};

fn row_to_note(row: &rusqlite::Row<'_>) -> rusqlite::Result<Note> {
    let color: String = row.get("color")?;
    let category: String = row.get("category")?;
    Ok(Note {
        id: row.get("id")?,
        title: row.get("title")?,
        content: row.get("content")?,
        color: if is_note_color(&color) {
            color
        } else {
            "default".to_string()
        },
        category: normalize_note_category(&category),
        pinned: row.get::<_, i64>("pinned")? == 1,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
    })
}

#[derive(Clone)]
pub struct NoteStore {
    pub db: Arc<Db>,
}

impl NoteStore {
    pub fn new(db: Arc<Db>) -> Self {
        Self { db }
    }

    fn get_by_id(&self, id: &str) -> Option<Note> {
        self.db
            .conn()
            .query_row("SELECT * FROM notes WHERE id = ?", [id], |row| {
                row_to_note(row)
            })
            .ok()
    }

    pub fn get_all(&self) -> Vec<Note> {
        let conn = self.db.conn();
        let Ok(mut statement) = conn
            .prepare("SELECT * FROM notes ORDER BY pinned DESC, updated_at DESC, created_at DESC")
        else {
            return Vec::new();
        };
        let result = match statement.query_map([], row_to_note) {
            Ok(iter) => iter.filter_map(|row| row.ok()).collect(),
            Err(_) => Vec::new(),
        };
        result
    }

    pub fn create(&self, draft: &NoteDraft) -> Note {
        let now = now_ms();
        let note = Note {
            id: uuid::Uuid::new_v4().to_string(),
            title: draft.title.clone(),
            content: draft.content.clone(),
            color: if is_note_color(&draft.color) {
                draft.color.clone()
            } else {
                "default".to_string()
            },
            category: normalize_note_category(&draft.category),
            pinned: draft.pinned,
            created_at: now,
            updated_at: now,
        };
        let _ = self.db.conn().execute(
            r#"INSERT INTO notes (
                id, title, content, color, category, pinned, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?)"#,
            rusqlite::params![
                note.id,
                note.title,
                note.content,
                note.color,
                note.category,
                if note.pinned { 1 } else { 0 },
                note.created_at,
                note.updated_at
            ],
        );
        note
    }

    pub fn update(&self, id: &str, draft: &NoteDraft) -> Option<Note> {
        let current = self.get_by_id(id)?;
        let updated = Note {
            title: draft.title.clone(),
            content: draft.content.clone(),
            color: if is_note_color(&draft.color) {
                draft.color.clone()
            } else {
                "default".to_string()
            },
            category: normalize_note_category(&draft.category),
            pinned: draft.pinned,
            updated_at: now_ms(),
            ..current
        };
        let _ = self.db.conn().execute(
            r#"UPDATE notes SET
                title = ?, content = ?, color = ?, category = ?, pinned = ?, updated_at = ?
              WHERE id = ?"#,
            rusqlite::params![
                updated.title,
                updated.content,
                updated.color,
                updated.category,
                if updated.pinned { 1 } else { 0 },
                updated.updated_at,
                id
            ],
        );
        Some(updated)
    }

    pub fn set_category(&self, ids: &[String], category: &str) -> i64 {
        if ids.is_empty() {
            return 0;
        }
        let target = normalize_note_category(category);
        let conn = self.db.conn();
        let Ok(mut statement) = conn.prepare("UPDATE notes SET category = ? WHERE id = ?") else {
            return 0;
        };
        let mut affected = 0i64;
        for id in ids {
            if id.is_empty() {
                continue;
            }
            if let Ok(result) = statement.execute(rusqlite::params![target, id]) {
                affected += result as i64;
            }
        }
        affected
    }

    pub fn rename_category(&self, from: &str, to: &str) -> i64 {
        let source = normalize_note_category(from);
        let target = normalize_note_category(to);
        if source.is_empty() || target.is_empty() || source == target {
            return 0;
        }
        self.db
            .conn()
            .execute(
                "UPDATE notes SET category = ? WHERE category = ?",
                rusqlite::params![target, source],
            )
            .map(|count| count as i64)
            .unwrap_or(0)
    }

    pub fn remove_category(&self, name: &str) -> i64 {
        let source = normalize_note_category(name);
        if source.is_empty() {
            return 0;
        }
        self.db
            .conn()
            .execute(
                "UPDATE notes SET category = '' WHERE category = ?",
                [source],
            )
            .map(|count| count as i64)
            .unwrap_or(0)
    }

    pub fn remove(&self, id: &str) {
        let _ = self
            .db
            .conn()
            .execute("DELETE FROM notes WHERE id = ?", [id]);
    }
}

fn broadcast(app: &AppHandle, store: &NoteStore) {
    let _ = app.emit("notes:changed", store.get_all());
}

#[tauri::command]
pub fn notes_list(state: State<'_, AppState>) -> Vec<Note> {
    state.notes.get_all()
}

#[tauri::command]
pub fn notes_create(app: AppHandle, state: State<'_, AppState>, draft: NoteDraft) -> Note {
    let note = state.notes.create(&draft);
    broadcast(&app, &state.notes);
    note
}

#[tauri::command]
pub fn notes_update(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    draft: NoteDraft,
) -> Option<Note> {
    let note = state.notes.update(&id, &draft);
    broadcast(&app, &state.notes);
    note
}

#[tauri::command]
pub fn notes_delete(app: AppHandle, state: State<'_, AppState>, id: String) {
    state.notes.remove(&id);
    broadcast(&app, &state.notes);
}

#[tauri::command]
pub fn notes_set_category(
    app: AppHandle,
    state: State<'_, AppState>,
    ids: Vec<String>,
    category: String,
) -> i64 {
    let affected = state.notes.set_category(&ids, &category);
    broadcast(&app, &state.notes);
    affected
}

#[tauri::command]
pub fn notes_rename_category(
    app: AppHandle,
    state: State<'_, AppState>,
    from: String,
    to: String,
) -> i64 {
    let affected = state.notes.rename_category(&from, &to);
    broadcast(&app, &state.notes);
    affected
}

#[tauri::command]
pub fn notes_remove_category(app: AppHandle, state: State<'_, AppState>, name: String) -> i64 {
    let affected = state.notes.remove_category(&name);
    broadcast(&app, &state.notes);
    affected
}
