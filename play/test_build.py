import shutil
import tempfile
import unittest
from contextlib import redirect_stderr
from io import StringIO
from pathlib import Path
from urllib.error import URLError

from build import SHELL, assemble


class PlayTest(unittest.TestCase):
    def test_missing_first_manifest_stops_upload(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "experiments/broken").mkdir(parents=True)
            with redirect_stderr(StringIO()), self.assertRaises(URLError):
                assemble(root, root.as_uri())

    def test_failed_build_reuses_verified_files_and_scoped_headers(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            experiments = root / "experiments"
            legacy = experiments / "remote-builds/public"
            legacy.mkdir(parents=True)
            for file in ("index.html", "remote-builds.mp4", "remote-builds.png", "tv.png"):
                (legacy / file).write_text(file)
            app = experiments / "demo"
            app.mkdir()
            (app / "headers.json").write_text('{"Cross-Origin-Opener-Policy":"same-origin"}')
            script = app / "build.sh"
            script.write_text('echo demo > "$OUT_DIR/index.html"\necho asset > "$OUT_DIR/data"')
            self.assertEqual(assemble(root), [])
            dist = root / "dist"
            previous = dist.rename(root / "previous")

            script.write_text('echo partial > "$OUT_DIR/index.html"\nexit 1')
            (app / "headers.json").unlink()
            new = experiments / "new/public"
            new.mkdir(parents=True)
            (new / "index.html").write_text("new page")
            (experiments / "bad").mkdir()
            (experiments / "bad/headers.json").write_text('{"X-Test":"x\\n/*"}')
            shutil.copytree(new, experiments / "bad/public")
            shutil.copytree(new, experiments / "invalid/public")
            (experiments / "invalid/public/bad:name").touch()
            with redirect_stderr(StringIO()):
                self.assertEqual(assemble(root, previous.as_uri()), ["bad", "demo", "invalid"])
            self.assertEqual((dist / "new/index.html").read_bytes(), b"new page" + SHELL)
            self.assertFalse((dist / "bad").exists())
            self.assertEqual((dist / "demo/index.html").read_bytes(), b"demo\n" + SHELL)
            self.assertEqual((dist / "demo/data").read_text(), "asset\n")
            self.assertEqual(
                (dist / "_headers").read_text(),
                "/demo\n  Cross-Origin-Opener-Policy: same-origin\n"
                "/demo/*\n  Cross-Origin-Opener-Policy: same-origin\n",
            )
            self.assertEqual((dist / "remote-builds.html").read_bytes(), b"index.html" + SHELL)
            for route in ("tv", "player"):
                self.assertEqual(
                    (dist / f"{route}.html").read_bytes(),
                    (experiments / "remote-builds/public/index.html").read_bytes(),
                )
            (previous / "demo/data").write_text("wrong version")
            with redirect_stderr(StringIO()), self.assertRaisesRegex(ValueError, "checksum"):
                assemble(root, previous.as_uri())
