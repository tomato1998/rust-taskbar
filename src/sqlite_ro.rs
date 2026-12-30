use crate::win_util::to_wide;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::fs;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::OnceLock;
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

const SQLITE_OK: c_int = 0;
const SQLITE_ROW: c_int = 100;
const SQLITE_OPEN_READONLY: c_int = 0x0000_0001;
const SQLITE_NULL: c_int = 5;

type Sqlite3OpenV2Fn =
    unsafe extern "C" fn(*const c_char, *mut *mut c_void, c_int, *const c_char) -> c_int;
type Sqlite3CloseV2Fn = unsafe extern "C" fn(*mut c_void) -> c_int;
type Sqlite3PrepareV2Fn = unsafe extern "C" fn(
    *mut c_void,
    *const c_char,
    c_int,
    *mut *mut c_void,
    *mut *const c_char,
) -> c_int;
type Sqlite3StepFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type Sqlite3FinalizeFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type Sqlite3ColumnCountFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type Sqlite3ColumnTypeFn = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
type Sqlite3ColumnTextFn = unsafe extern "C" fn(*mut c_void, c_int) -> *const u8;
type Sqlite3ColumnBytesFn = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
type Sqlite3ColumnBlobFn = unsafe extern "C" fn(*mut c_void, c_int) -> *const u8;

struct WinSqliteApi {
    open_v2: Sqlite3OpenV2Fn,
    close_v2: Sqlite3CloseV2Fn,
    prepare_v2: Sqlite3PrepareV2Fn,
    step: Sqlite3StepFn,
    finalize: Sqlite3FinalizeFn,
    column_count: Sqlite3ColumnCountFn,
    column_type: Sqlite3ColumnTypeFn,
    column_text: Sqlite3ColumnTextFn,
    column_bytes: Sqlite3ColumnBytesFn,
    column_blob: Sqlite3ColumnBlobFn,
}

unsafe impl Send for WinSqliteApi {}
unsafe impl Sync for WinSqliteApi {}

static API: OnceLock<Option<WinSqliteApi>> = OnceLock::new();

fn load_api() -> Option<&'static WinSqliteApi> {
    API.get_or_init(|| unsafe {
        let dll = to_wide("winsqlite3.dll");
        let h = LoadLibraryW(dll.as_ptr());
        if h.is_null() {
            return None;
        }
        macro_rules! sym {
            ($name:expr, $ty:ty) => {{
                let p = GetProcAddress(h, $name.as_ptr() as *const u8)?;
                std::mem::transmute::<unsafe extern "system" fn() -> isize, $ty>(p)
            }};
        }
        Some(WinSqliteApi {
            open_v2: sym!(c"sqlite3_open_v2", Sqlite3OpenV2Fn),
            close_v2: sym!(c"sqlite3_close_v2", Sqlite3CloseV2Fn),
            prepare_v2: sym!(c"sqlite3_prepare_v2", Sqlite3PrepareV2Fn),
            step: sym!(c"sqlite3_step", Sqlite3StepFn),
            finalize: sym!(c"sqlite3_finalize", Sqlite3FinalizeFn),
            column_count: sym!(c"sqlite3_column_count", Sqlite3ColumnCountFn),
            column_type: sym!(c"sqlite3_column_type", Sqlite3ColumnTypeFn),
            column_text: sym!(c"sqlite3_column_text", Sqlite3ColumnTextFn),
            column_bytes: sym!(c"sqlite3_column_bytes", Sqlite3ColumnBytesFn),
            column_blob: sym!(c"sqlite3_column_blob", Sqlite3ColumnBlobFn),
        })
    })
    .as_ref()
}

#[cfg(test)]
pub fn is_available() -> bool {
    load_api().is_some()
}

/// Copies a SQLite database (plus its `-wal` and `-shm` sidecars if present) to a temporary
/// directory, opens it read-only via Windows built-in `winsqlite3.dll`, executes `sql`,
/// returns every row as `Vec<Option<String>>`, and deletes the temp copy on exit.
/// This guarantees zero locking interference with live Windows/App databases.
pub fn query_snapshot_rows(
    db_path: &Path,
    tag: &str,
    sql: &str,
) -> Result<Vec<Vec<Option<String>>>, String> {
    let api = load_api().ok_or_else(|| "系统 winsqlite3.dll 不可用".to_string())?;
    if !db_path.exists() {
        return Err("数据库文件不存在".to_string());
    }

    let snap_dir = std::env::temp_dir().join("rust_taskbar_sqlite");
    let _ = fs::create_dir_all(&snap_dir);

    let pid = std::process::id();
    let base_name = format!("{tag}_{pid}.db");
    let snap_db = snap_dir.join(&base_name);
    let snap_wal = snap_dir.join(format!("{base_name}-wal"));
    let snap_shm = snap_dir.join(format!("{base_name}-shm"));

    // Clean stale sidecars first
    let _ = fs::remove_file(&snap_wal);
    let _ = fs::remove_file(&snap_shm);

    fs::copy(db_path, &snap_db).map_err(|e| format!("复制数据库快照失败: {e}"))?;

    let src_wal = append_suffix(db_path, "-wal");
    if src_wal.exists() {
        let _ = fs::copy(&src_wal, &snap_wal);
    }
    let src_shm = append_suffix(db_path, "-shm");
    if src_shm.exists() {
        let _ = fs::copy(&src_shm, &snap_shm);
    }

    let res = query_file_direct(api, &snap_db, sql);

    let _ = fs::remove_file(&snap_db);
    let _ = fs::remove_file(&snap_wal);
    let _ = fs::remove_file(&snap_shm);

    res
}

fn append_suffix(p: &Path, suffix: &str) -> PathBuf {
    let mut s = p.as_os_str().to_os_string();
    s.push(suffix);
    PathBuf::from(s)
}

fn query_file_direct(
    api: &WinSqliteApi,
    path: &Path,
    sql: &str,
) -> Result<Vec<Vec<Option<String>>>, String> {
    let path_str = path.to_string_lossy();
    let c_path = CString::new(path_str.as_bytes()).map_err(|_| "路径包含空字节".to_string())?;
    let c_sql = CString::new(sql).map_err(|_| "SQL 包含空字节".to_string())?;

    unsafe {
        let mut db: *mut c_void = ptr::null_mut();
        let rc = (api.open_v2)(c_path.as_ptr(), &mut db, SQLITE_OPEN_READONLY, ptr::null());
        if rc != SQLITE_OK || db.is_null() {
            if !db.is_null() {
                (api.close_v2)(db);
            }
            return Err(format!("sqlite3_open_v2 失败 (rc={rc})"));
        }

        let mut stmt: *mut c_void = ptr::null_mut();
        let prc = (api.prepare_v2)(db, c_sql.as_ptr(), -1, &mut stmt, ptr::null_mut());
        if prc != SQLITE_OK || stmt.is_null() {
            (api.close_v2)(db);
            return Err(format!("sqlite3_prepare_v2 失败 (rc={prc})"));
        }

        let col_count = (api.column_count)(stmt).max(0);
        let mut rows = Vec::new();
        while (api.step)(stmt) == SQLITE_ROW {
            let mut row = Vec::with_capacity(col_count as usize);
            for col in 0..col_count {
                let ctype = (api.column_type)(stmt, col);
                if ctype == SQLITE_NULL {
                    row.push(None);
                } else if ctype == 4 {
                    // BLOB (e.g., Windows wpndatabase Payload XML stored as UTF-8 blob)
                    let ptr_b = (api.column_blob)(stmt, col);
                    let len = (api.column_bytes)(stmt, col).max(0) as usize;
                    if ptr_b.is_null() || len == 0 {
                        row.push(Some(String::new()));
                    } else {
                        let slice = std::slice::from_raw_parts(ptr_b, len);
                        row.push(Some(String::from_utf8_lossy(slice).into_owned()));
                    }
                } else {
                    let ptr_t = (api.column_text)(stmt, col);
                    if ptr_t.is_null() {
                        row.push(None);
                    } else {
                        let s = CStr::from_ptr(ptr_t as *const c_char)
                            .to_string_lossy()
                            .into_owned();
                        row.push(Some(s));
                    }
                }
            }
            rows.push(row);
        }

        (api.finalize)(stmt);
        (api.close_v2)(db);
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn winsqlite3_dll_is_loadable_on_windows() {
        assert!(is_available());
    }
}
