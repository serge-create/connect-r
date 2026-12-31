#include <stdlib.h>
#include <string.h>
#include <stdio.h>

/*
 * Make all standard SQLite3 API symbols internal (static) to this translation
 * unit so there are zero linker symbol collisions with rusqlite's bundled
 * libsqlite3-sys.
 */
#define SQLITE_API static
#define SQLITE_EXTERN

#ifndef SQLITE_HAS_CODEC
#define SQLITE_HAS_CODEC 1
#endif
#ifndef SQLITE_THREADSAFE
#define SQLITE_THREADSAFE 1
#endif
#ifndef SQLITE_TEMP_STORE
#define SQLITE_TEMP_STORE 2
#endif
#ifndef SQLITE_OMIT_LOAD_EXTENSION
#define SQLITE_OMIT_LOAD_EXTENSION 1
#endif
#ifndef SQLITE_TRUSTED_SCHEMA
#define SQLITE_TRUSTED_SCHEMA 0
#endif
#ifndef SQLITE_DQS
#define SQLITE_DQS 0
#endif

#include "sqlite3mc_amalgamation.c"

typedef struct {
    char *user_id;
    char *login;
    char *token;
    char *api_url;
    int remember_me;
    int has_auth_row;
} ConnectMcSharedSettings;

static void set_err(char *err_buf, size_t err_buf_len, const char *msg) {
    if (err_buf && err_buf_len > 0) {
        if (!msg) msg = "unknown sqlite3mc error";
        strncpy(err_buf, msg, err_buf_len - 1);
        err_buf[err_buf_len - 1] = '\0';
    }
}

static char *dup_col_text(sqlite3_stmt *stmt, int col) {
    const unsigned char *txt = sqlite3_column_text(stmt, col);
    int len = sqlite3_column_bytes(stmt, col);
    if (!txt || len <= 0) {
        char *empty = (char *)malloc(1);
        if (empty) empty[0] = '\0';
        return empty;
    }
    char *buf = (char *)malloc((size_t)len + 1);
    if (!buf) return NULL;
    memcpy(buf, txt, (size_t)len);
    buf[len] = '\0';
    return buf;
}

static int open_and_key(
    const char *db_path_utf8,
    const char *key_utf8,
    int flags,
    sqlite3 **out_db,
    char *err_buf,
    size_t err_buf_len
) {
    sqlite3 *db = NULL;
    int rc = sqlite3_open_v2(db_path_utf8, &db, flags, NULL);
    if (rc != SQLITE_OK) {
        set_err(err_buf, err_buf_len, db ? sqlite3_errmsg(db) : "sqlite3_open_v2 failed");
        if (db) sqlite3_close(db);
        return rc != SQLITE_OK ? rc : SQLITE_ERROR;
    }

    int defensive_val = 0;
    rc = sqlite3_db_config(db, SQLITE_DBCONFIG_DEFENSIVE, 1, &defensive_val);
    if (rc != SQLITE_OK || defensive_val != 1) {
        set_err(err_buf, err_buf_len, "failed to enable SQLITE_DBCONFIG_DEFENSIVE");
        sqlite3_close(db);
        return rc != SQLITE_OK ? rc : SQLITE_ERROR;
    }
    int trusted_val = 1;
    rc = sqlite3_db_config(db, SQLITE_DBCONFIG_TRUSTED_SCHEMA, 0, &trusted_val);
    if (rc != SQLITE_OK || trusted_val != 0) {
        set_err(err_buf, err_buf_len, "failed to disable SQLITE_DBCONFIG_TRUSTED_SCHEMA");
        sqlite3_close(db);
        return rc != SQLITE_OK ? rc : SQLITE_ERROR;
    }

    char *errmsg = NULL;
    rc = sqlite3_exec(db, "PRAGMA cipher = 'sqlcipher';", NULL, NULL, &errmsg);
    if (rc != SQLITE_OK) {
        set_err(err_buf, err_buf_len, errmsg ? errmsg : sqlite3_errmsg(db));
        if (errmsg) sqlite3_free(errmsg);
        sqlite3_close(db);
        return rc;
    }

    if (key_utf8 && key_utf8[0] != '\0') {
        rc = sqlite3_key(db, key_utf8, (int)strlen(key_utf8));
        if (rc != SQLITE_OK) {
            set_err(err_buf, err_buf_len, sqlite3_errmsg(db));
            sqlite3_close(db);
            return rc;
        }
    }

    *out_db = db;
    return SQLITE_OK;
}

void connect_mc_free_shared_settings(ConnectMcSharedSettings *out) {
    if (!out) return;
    if (out->user_id) {
        free(out->user_id);
        out->user_id = NULL;
    }
    if (out->login) {
        free(out->login);
        out->login = NULL;
    }
    if (out->token) {
        volatile char *p = (volatile char *)out->token;
        size_t len = strlen(out->token);
        for (size_t i = 0; i < len; ++i) {
            p[i] = 0;
        }
        free(out->token);
        out->token = NULL;
    }
    if (out->api_url) {
        free(out->api_url);
        out->api_url = NULL;
    }
    out->remember_me = 0;
    out->has_auth_row = 0;
}

int connect_mc_read_shared_settings(
    const char *db_path_utf8,
    const char *key_utf8,
    ConnectMcSharedSettings *out,
    char *err_buf,
    size_t err_buf_len
) {
    if (!db_path_utf8 || !out) {
        set_err(err_buf, err_buf_len, "null argument");
        return SQLITE_MISUSE;
    }
    memset(out, 0, sizeof(*out));

    sqlite3 *db = NULL;
    int rc = open_and_key(db_path_utf8, key_utf8, SQLITE_OPEN_READWRITE, &db, err_buf, err_buf_len);
    if (rc != SQLITE_OK) {
        return rc;
    }

    /* Verify decryption succeeded (and complete WAL recovery on the snapshot) before reading. */
    sqlite3_stmt *stmt = NULL;
    rc = sqlite3_prepare_v2(db, "SELECT count(*) FROM sqlite_master;", -1, &stmt, NULL);
    if (rc != SQLITE_OK) {
        set_err(err_buf, err_buf_len, sqlite3_errmsg(db));
        sqlite3_close(db);
        return rc;
    }
    rc = sqlite3_step(stmt);
    sqlite3_finalize(stmt);
    stmt = NULL;
    if (rc != SQLITE_ROW && rc != SQLITE_DONE) {
        set_err(err_buf, err_buf_len, sqlite3_errmsg(db));
        sqlite3_close(db);
        return rc;
    }

    /* Enforce read-only mode before querying untrusted external tables. */
    char *qonly_err = NULL;
    rc = sqlite3_exec(db, "PRAGMA query_only = ON;", NULL, NULL, &qonly_err);
    if (rc != SQLITE_OK) {
        set_err(err_buf, err_buf_len, qonly_err ? qonly_err : sqlite3_errmsg(db));
        if (qonly_err) sqlite3_free(qonly_err);
        sqlite3_close(db);
        return rc;
    }

    /* Read authData */
    rc = sqlite3_prepare_v2(
        db,
        "SELECT COALESCE(userId, ''), COALESCE(login, ''), COALESCE(token, ''), COALESCE(rememberMe, 1) "
        "FROM authData LIMIT 1;",
        -1,
        &stmt,
        NULL
    );
    if (rc == SQLITE_OK) {
        rc = sqlite3_step(stmt);
        if (rc == SQLITE_ROW) {
            out->user_id = dup_col_text(stmt, 0);
            out->login = dup_col_text(stmt, 1);
            out->token = dup_col_text(stmt, 2);
            out->remember_me = sqlite3_column_int(stmt, 3) != 0 ? 1 : 0;
            out->has_auth_row = 1;
        }
        sqlite3_finalize(stmt);
        stmt = NULL;
    }

    /* Read prefsGlobalData (optional — apiUrl may be absent or empty) */
    rc = sqlite3_prepare_v2(
        db,
        "SELECT COALESCE(apiUrl, '') FROM prefsGlobalData LIMIT 1;",
        -1,
        &stmt,
        NULL
    );
    if (rc == SQLITE_OK) {
        rc = sqlite3_step(stmt);
        if (rc == SQLITE_ROW) {
            out->api_url = dup_col_text(stmt, 0);
        }
        sqlite3_finalize(stmt);
        stmt = NULL;
    }

    sqlite3_close(db);
    return SQLITE_OK;
}

#ifdef CONNECT_SQLITE3MC_TEST_UTILS
int connect_mc_count_tables(
    const char *db_path_utf8,
    const char *key_utf8,
    int *out_count,
    char *err_buf,
    size_t err_buf_len
) {
    if (!db_path_utf8 || !out_count) {
        set_err(err_buf, err_buf_len, "null argument");
        return SQLITE_MISUSE;
    }
    *out_count = 0;

    sqlite3 *db = NULL;
    int rc = open_and_key(db_path_utf8, key_utf8, SQLITE_OPEN_READWRITE, &db, err_buf, err_buf_len);
    if (rc != SQLITE_OK) {
        return rc;
    }

    sqlite3_stmt *stmt = NULL;
    rc = sqlite3_prepare_v2(
        db,
        "SELECT count(*) FROM sqlite_master WHERE type = 'table';",
        -1,
        &stmt,
        NULL
    );
    if (rc != SQLITE_OK) {
        set_err(err_buf, err_buf_len, sqlite3_errmsg(db));
        sqlite3_close(db);
        return rc;
    }
    rc = sqlite3_step(stmt);
    if (rc == SQLITE_ROW) {
        *out_count = sqlite3_column_int(stmt, 0);
        rc = SQLITE_OK;
    } else {
        set_err(err_buf, err_buf_len, sqlite3_errmsg(db));
    }
    sqlite3_finalize(stmt);
    sqlite3_close(db);
    return rc;
}

int connect_mc_exec_encrypted(
    const char *db_path_utf8,
    const char *key_utf8,
    const char *sql_utf8,
    int keep_wal_open_uncheckpointed,
    char *err_buf,
    size_t err_buf_len
) {
    if (!db_path_utf8 || !sql_utf8) {
        set_err(err_buf, err_buf_len, "null argument");
        return SQLITE_MISUSE;
    }

    sqlite3 *db = NULL;
    int rc = open_and_key(
        db_path_utf8,
        key_utf8,
        SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE,
        &db,
        err_buf,
        err_buf_len
    );
    if (rc != SQLITE_OK) {
        return rc;
    }

    char *errmsg = NULL;
    rc = sqlite3_exec(db, "PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;", NULL, NULL, &errmsg);
    if (rc != SQLITE_OK) {
        set_err(err_buf, err_buf_len, errmsg ? errmsg : sqlite3_errmsg(db));
        if (errmsg) sqlite3_free(errmsg);
        sqlite3_close(db);
        return rc;
    }

    if (keep_wal_open_uncheckpointed) {
        /* Disable auto-checkpoint so writes remain in the -wal file for testing WAL snapshot reads. */
        sqlite3_wal_autocheckpoint(db, 0);
        int enable = 1;
        sqlite3_file_control(db, "main", SQLITE_FCNTL_PERSIST_WAL, &enable);
    }

    rc = sqlite3_exec(db, sql_utf8, NULL, NULL, &errmsg);
    if (rc != SQLITE_OK) {
        set_err(err_buf, err_buf_len, errmsg ? errmsg : sqlite3_errmsg(db));
        if (errmsg) sqlite3_free(errmsg);
        sqlite3_close(db);
        return rc;
    }

    sqlite3_close(db);
    return SQLITE_OK;
}
#endif /* CONNECT_SQLITE3MC_TEST_UTILS */
