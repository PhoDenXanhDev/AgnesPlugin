import sys
import shutil
import sqlite3
import apsw

from pathlib import Path

DB_BASE_KEY = bytes.fromhex("F170CEA**********70BD1")

GLOBAL_DB_KEY = bytes.fromhex(
    "36236****************5503F" "355D7**********8742959" "372453"
)

EXPECTED_KEY = "C753A5E8F5F78**********FB" "F9A896**********E7FDE8EAF0"


def derive_key():
    key = bytes(
        value ^ DB_BASE_KEY[i % len(DB_BASE_KEY)]
        for i, value in enumerate(GLOBAL_DB_KEY)
    )

    assert key.hex().upper() == EXPECTED_KEY
    return key


def decrypt_database(source_path, output_path):

    source_path = Path(source_path).resolve()
    output_path = Path(output_path).resolve()

    if not source_path.is_file():
        raise FileNotFoundError(source_path)

    if source_path == output_path:
        raise ValueError("Source and output must be different")

    if output_path.exists():
        raise FileExistsError(f"Output already exists: {output_path}")

    key = derive_key()

    print("[+] Key derivation successful")
    print(f"[+] Key length: {len(key)} bytes")

    created = False
    conn = None

    try:
        print("[+] Copying original database...")
        shutil.copy2(source_path, output_path)
        created = True

        print("[+] Opening copied database...")

        conn = apsw.Connection(str(output_path))

        conn.pragma("cipher", "chacha20")
        conn.pragma("hexkey", key.hex())

        conn.execute("SELECT name FROM sqlite_master LIMIT 1").fetchall()

        print("[+] ChaCha20 decryption successful")

        print("[+] Removing encryption...")

        conn.execute("PRAGMA rekey = ''")

        conn.close()
        conn = None

        with output_path.open("rb") as f:
            header = f.read(16)

        if header != b"SQLite format 3\x00":
            raise RuntimeError("Plaintext header verification failed")

        with sqlite3.connect(str(output_path)) as db:
            result = db.execute("PRAGMA quick_check").fetchone()

            if not result or result[0] != "ok":
                raise RuntimeError(f"Integrity check failed: {result}")

        print("[+] SQLite integrity: OK")
        print("[+] Encryption removed successfully")
        print(f"[+] Output: {output_path}")

    except Exception:
        if conn is not None:
            conn.close()

        if created and output_path.exists():
            output_path.unlink()

        raise


if __name__ == "__main__":

    if len(sys.argv) < 2:
        print("Usage: python broke_lock.py " "<input.db> [output.db]")
        sys.exit(1)

    source = Path(sys.argv[1])

    output = (
        Path(sys.argv[2])
        if len(sys.argv) > 2
        else source.with_name(source.name + "_unlocked.db")
    )

    try:
        decrypt_database(source, output)

    except Exception as e:
        print(f"\n[ERROR] {type(e).__name__}: {e}")
        sys.exit(1)
