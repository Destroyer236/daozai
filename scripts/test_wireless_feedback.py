import json
import unittest
from wireless_feedback import summary


def comment(author, model="迈从 A7 V3", result="ok", **extra):
    row = dict(usb="3837:1018", model=model, result=result, hid=["02-FF01-0001"],
               route="Halo", version="0.6.77", pack="1.5.20", component="1.19.17")
    row.update(extra)
    return {"user": {"id": author}, "id": 1000 + author,
            "body": "岛仔无线适配 v1\n~~~json\n" + json.dumps(row) + "\n~~~"}


class Reports(unittest.TestCase):
    def test_untrusted_fields(self):
        rows = [comment(1, "bad|field"), comment(2, serial="secret"), comment(3, result=[]),
                comment(4, hid=[{}]), comment(5, "bad\n@name"), comment(6, "bad", usb="not:a:device")]
        report = summary(rows)
        self.assertNotIn("3837:1018", report)
        self.assertNotIn("secret", report)
        self.assertIn("格式异常 6", report)

    def test_latest_for_author_and_shared_id(self):
        rows = [comment(1), comment(1, result="wrong"), comment(2, "迈从 K5 Ultra", "missing"),
                comment(3, "迈从 a7 v3", "ok")]
        report = summary(rows)
        self.assertIn("共用编号", report)
        self.assertIn("读数冲突", report)
        self.assertIn("待适配", report)
        self.assertEqual(report.count("3837:1018"), 2)
        self.assertIn("有效 3", report)
        self.assertNotIn("已验证", report)

    def test_ignore_unrelated_posts(self):
        self.assertIn("有效 0", summary([{"body": "普通讨论"}]))
        self.assertIn("待复核", summary([comment(1)]))
