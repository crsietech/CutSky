# SPDX-License-Identifier: AGPL-3.0-or-later
import hashlib
import pathlib
import tempfile
import unittest

from models import inventory


class InventoryTests(unittest.TestCase):
    def test_only_equal_content_counts_as_installed(self):
        model = dict(id="example", file="weights", bytes=4, sha256=hashlib.sha256(b"good").hexdigest())
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            def status():
                return inventory(root, [model])[0]["status"]
            self.assertEqual(status(), "missing")
            (root / "weights").write_bytes(b"bad")
            self.assertEqual(status(), "name-only")
            (root / "weights").write_bytes(b"evil")
            self.assertEqual(status(), "name-only")
            (root / "renamed").write_bytes(b"good")
            self.assertEqual(status(), "verified")


if __name__ == "__main__":
    unittest.main()
