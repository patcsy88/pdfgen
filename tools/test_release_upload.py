"""Tests for tools/release-upload.py against a fake `gh`. Run: python3 -m unittest discover -s tools"""
import hashlib
import importlib.util
import json
import tempfile
import unittest
from pathlib import Path

TOOLS = Path(__file__).resolve().parent

spec = importlib.util.spec_from_file_location("release_upload", TOOLS / "release-upload.py")
ru = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ru)

REPO = "owner/repo"
TAG = "v1.2.3"


def digest(data):
    return "sha256:" + hashlib.sha256(data).hexdigest()


class FakeGh:
    """The parts of `gh` that release-upload.py uses, over an in-memory list of releases.

    Like the real one, `release upload` fails on an existing asset unless --clobber is given, and `api` lists drafts.
    """

    def __init__(self, releases, pretty=False):
        self.releases = releases
        self.pretty = pretty
        self.calls = []

    def __call__(self, args):
        self.calls.append(args)
        if args[0] == "api":
            self.assert_flag_value(args, "--jq", ru.RELEASES_JQ)
            return "".join(json.dumps(r, indent=2 if self.pretty else None) + "\n" for r in self.releases)
        if args[:2] == ["release", "create"]:
            assert "--repo" in args and args[args.index("--repo") + 1] == REPO
            self.releases.insert(0, {"tag": args[2], "draft": "--draft" in args, "assets": []})
            return ""
        if args[:2] == ["release", "upload"]:
            path = Path(args[3])
            release = next(r for r in self.releases if r["tag"] == args[2])
            old = [a for a in release["assets"] if a["name"] == path.name]
            if old and "--clobber" not in args:
                raise ru.ReleaseError(f"asset {path.name} already exists")
            release["assets"] = [a for a in release["assets"] if a["name"] != path.name] + [{"name": path.name, "digest": digest(path.read_bytes())}]
            return ""
        raise AssertionError(f"unexpected gh call {args}")

    @staticmethod
    def assert_flag_value(args, flag, value):
        assert args[args.index(flag) + 1] == value

    def verbs(self):
        return [" ".join(c[:2]) for c in self.calls]


class Upload(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = Path(tmp.name)
        self.logged = []

    def files(self, **contents):
        out = []
        for name, data in contents.items():
            path = self.dir / name
            path.write_bytes(data)
            out.append(path)
        return out

    def run_upload(self, gh, files):
        return ru.upload(gh, REPO, TAG, files, log=self.logged.append)

    def asset_names(self, gh, tag=TAG):
        return sorted(a["name"] for a in next(r for r in gh.releases if r["tag"] == tag)["assets"])

    def test_no_release_creates_a_draft_without_notes_and_uploads_everything(self):
        gh = FakeGh([{"tag": "v1.2.2", "draft": False, "assets": []}])
        files = self.files(**{"a.tar.gz": b"a", "b.zip": b"b", "SHA256SUMS": b"s"})
        uploaded, skipped = self.run_upload(gh, files)
        self.assertEqual((sorted(uploaded), skipped), (["SHA256SUMS", "a.tar.gz", "b.zip"], []))
        creates = [c for c in gh.calls if c[:2] == ["release", "create"]]
        self.assertEqual(len(creates), 1)
        create = creates[0]
        self.assertIn("--draft", create)
        self.assertIn("--verify-tag", create)  # never let gh invent the tag from the default branch
        self.assertEqual(create[create.index("--notes") + 1], "")  # the maintainer writes them
        self.assertEqual(create[create.index("--title") + 1], "pdfgen 1.2.3")
        release = next(r for r in gh.releases if r["tag"] == TAG)
        self.assertTrue(release["draft"])
        self.assertEqual(self.asset_names(gh), ["SHA256SUMS", "a.tar.gz", "b.zip"])

    def test_existing_release_gets_only_the_missing_assets_and_keeps_the_others_untouched(self):
        old = digest(b"old bytes")
        gh = FakeGh([{"tag": TAG, "draft": True, "assets": [{"name": "a.tar.gz", "digest": old}, {"name": "b.zip", "digest": digest(b"b")}]}])
        files = self.files(**{"a.tar.gz": b"NEW bytes, same name", "b.zip": b"b", "c.cdx.json": b"c"})
        uploaded, skipped = self.run_upload(gh, files)
        self.assertEqual((uploaded, skipped), (["c.cdx.json"], ["a.tar.gz", "b.zip"]))
        self.assertNotIn("release create", gh.verbs())
        self.assertEqual([c[3] for c in gh.calls if c[:2] == ["release", "upload"]], [str(self.dir / "c.cdx.json")])
        release = gh.releases[0]
        self.assertEqual(next(a["digest"] for a in release["assets"] if a["name"] == "a.tar.gz"), old, "an existing asset was replaced")
        self.assertTrue(any(line.startswith("::warning::a.tar.gz") for line in self.logged), self.logged)
        self.assertFalse(any(line.startswith("::warning::b.zip") for line in self.logged), "identical content needs no warning")

    def test_nothing_is_ever_uploaded_with_clobber(self):
        gh = FakeGh([{"tag": TAG, "draft": False, "assets": [{"name": "a", "digest": None}]}])
        self.run_upload(gh, self.files(a=b"1", b=b"2"))
        self.assertFalse([c for c in gh.calls if "--clobber" in c])

    def test_published_release_with_every_asset_is_left_alone(self):
        gh = FakeGh([{"tag": TAG, "draft": False, "assets": [{"name": "a", "digest": digest(b"1")}, {"name": "b", "digest": None}]}])
        uploaded, skipped = self.run_upload(gh, self.files(a=b"1", b=b"2"))
        self.assertEqual((uploaded, skipped), ([], ["a", "b"]))
        self.assertEqual(gh.verbs(), ["api --paginate"])

    def test_same_asset_names_on_another_tags_release_do_not_count(self):
        gh = FakeGh([{"tag": TAG, "draft": True, "assets": []}, {"tag": "v1.2.2", "draft": False, "assets": [{"name": "a", "digest": None}]}])
        uploaded, _ = self.run_upload(gh, self.files(a=b"1"))
        self.assertEqual(uploaded, ["a"])
        self.assertEqual(self.asset_names(gh, "v1.2.2"), ["a"])

    def test_the_release_is_found_in_pretty_printed_pages_too(self):
        gh = FakeGh([{"tag": "v1.2.4", "draft": False, "assets": []}, {"tag": TAG, "draft": True, "assets": [{"name": "a", "digest": None}]}], pretty=True)
        uploaded, skipped = self.run_upload(gh, self.files(a=b"1", b=b"2"))
        self.assertEqual((uploaded, skipped), (["b"], ["a"]))
        self.assertNotIn("release create", gh.verbs())

    def test_two_files_with_one_name_are_refused_before_anything_happens(self):
        (self.dir / "x").mkdir()
        gh = FakeGh([])
        with self.assertRaisesRegex(ru.ReleaseError, "same name"):
            self.run_upload(gh, self.files(a=b"1") + [self.dir / "x" / "a"])
        self.assertEqual(gh.calls, [])

    def test_a_failing_upload_stops_with_an_error(self):
        class Failing(FakeGh):
            def __call__(self, args):
                if args[:2] == ["release", "upload"]:
                    raise ru.ReleaseError("boom")
                return super().__call__(args)

        with self.assertRaisesRegex(ru.ReleaseError, "boom"):
            self.run_upload(Failing([{"tag": TAG, "draft": True, "assets": []}]), self.files(a=b"1"))


if __name__ == "__main__":
    unittest.main()
