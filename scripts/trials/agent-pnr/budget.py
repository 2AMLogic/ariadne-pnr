"""One trial's credit reservations, shared by the proxy and the host supervisor."""

import argparse
import sqlite3
import time
from contextlib import closing, contextmanager
from pathlib import Path

from tokens import CREDIT_SCALE

# Seconds to allow late usage after the client has stopped.
SETTLE = 180


class Budget:
    def __init__(self, directory):
        self.path = Path(directory).resolve() / "budget.sqlite3"

    @contextmanager
    def transaction(self):
        # rw never creates a replacement for a missing run database. Taking
        # the write lock before the read orders admission, settlement and stop.
        with closing(sqlite3.connect(self.path.as_uri() + "?mode=rw", uri=True)) as db, db:
            db.row_factory = sqlite3.Row
            db.execute("BEGIN IMMEDIATE")
            yield db

    def create(self, cap):
        if type(cap) is not int or not 0 < cap <= (2**63 - 1) // CREDIT_SCALE:
            raise ValueError("the proxy cap must be a positive whole number of plan credits")
        self.path.touch(exist_ok=False)  # a restart must never replenish a prior run
        with self.transaction() as db:
            db.execute("""CREATE TABLE budget (
                cap INTEGER NOT NULL, reserved INTEGER NOT NULL, charged INTEGER NOT NULL,
                reason TEXT, unknown INTEGER NOT NULL, bounded_turns INTEGER NOT NULL,
                CHECK (reserved >= 0 AND charged >= 0 AND charged + reserved <= cap)
            )""")
            db.execute("CREATE TABLE turns (id INTEGER PRIMARY KEY, units INTEGER NOT NULL)")
            db.execute("INSERT INTO budget VALUES (?, 0, 0, NULL, 0, 0)", (cap * CREDIT_SCALE,))

    def state(self):
        with self.transaction() as db:
            return db.execute("SELECT * FROM budget").fetchone()

    def reserve(self, turn, units):
        with self.transaction() as db:
            state = db.execute("SELECT * FROM budget").fetchone()
            if state["reason"]:
                return state["reason"]
            if units > state["cap"] - state["reserved"] - state["charged"]:
                db.execute("UPDATE budget SET reason = 'credit cap'")
                return "credit cap"
            db.execute("INSERT INTO turns VALUES (?, ?)", (turn, units))
            db.execute("UPDATE budget SET reserved = reserved + ?", (units,))
            return None

    def settle(self, turn, charge, bounded, unknown):
        """Apply a turn's charge once: a retry of a settled turn changes nothing."""
        with self.transaction() as db:
            found = db.execute("SELECT units FROM turns WHERE id = ?", (turn,)).fetchone()
            if found is None:
                return
            db.execute("DELETE FROM turns WHERE id = ?", (turn,))
            db.execute("UPDATE budget SET reserved = reserved - ?, charged = charged + ?, "
                       "bounded_turns = bounded_turns + ?", (found["units"], charge, bounded))
            if unknown:
                db.execute("UPDATE budget SET reason = 'accounting unavailable', unknown = 1")

    def stop(self, reason):
        with self.transaction() as db:
            db.execute("UPDATE budget SET reason = COALESCE(reason, ?)", (reason,))
            return db.execute("SELECT reason FROM budget").fetchone()[0]

    def drained(self, wait):
        deadline = time.monotonic() + wait
        while True:
            state = self.state()
            if not state["reserved"] or time.monotonic() >= deadline:
                return state
            time.sleep(1)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Verify the proxy's budget before starting an agent.")
    parser.add_argument("directory", type=Path)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--cap", type=int, help="expected cap of a fresh proxy")
    mode.add_argument("--close", action="store_true", help="close admission as an operator stop")
    mode.add_argument("--drain", action="store_true", help="close admission and wait for outstanding reservations")
    args = parser.parse_args()
    budget = Budget(args.directory)
    if args.close:
        budget.stop("operator stop")
    elif args.drain:
        budget.stop("operator stop")
        if budget.drained(SETTLE)["reserved"]:
            parser.exit(1, "the agent has stopped and the proxy is still waiting for usage\n")
    else:
        # A detached proxy may still be initializing when start checks it.
        deadline = time.monotonic() + 5
        while True:
            try:
                state = budget.state()
                break
            except sqlite3.OperationalError as error:
                if time.monotonic() >= deadline:
                    parser.exit(1, f"cannot read the proxy's budget: {error}\n")
                time.sleep(0.1)
        if state["cap"] != args.cap * CREDIT_SCALE or state["reason"] or state["reserved"] or state["charged"]:
            parser.exit(1, "the proxy needs a fresh budget matching the run cap\n")
