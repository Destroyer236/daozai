"""从 #267 的评论 JSON 汇总候选设备。所有反馈都要复核，不修改兼容包。"""
import json
import re
import sys
from collections import Counter, defaultdict


def parse_block(lines):
    if len(lines) != 4 or lines[1] != "~~~json" or lines[3] != "~~~" or len(lines[2]) > 2048:
        return None
    try:
        row = json.loads(lines[2])
    except (ValueError, RecursionError):
        return None
    if not isinstance(row, dict) or row.keys() != {"usb", "model", "hid", "route", "result", "version", "pack", "component"}:
        return None
    patterns = {"usb": r"[0-9A-F]{4}:[0-9A-F]{4}", "route": r"[A-Za-z0-9]{1,40}",
                "version": r"[0-9]{1,5}\.[0-9]{1,5}\.[0-9]{1,5}", "model": r"[\w .+()/（）-]{1,64}",
                "result": r"ok|wrong|missing|unlisted"}
    if any(not isinstance(row[k], str) or not re.fullmatch(p, row[k]) for k, p in patterns.items()):
        return None
    if any(row[key] is not None and (not isinstance(row[key], str) or
            not re.fullmatch(r"[0-9.]{1,32}", row[key])) for key in ("pack", "component")):
        return None
    hid = row["hid"]
    if not isinstance(hid, list) or len(hid) > 16 or any(
        not isinstance(h, str) or not re.fullmatch(r"(?:[0-9A-F]{2}|--)-[0-9A-F]{4}-[0-9A-F]{4}", h)
        for h in hid
    ):
        return None
    row["model"] = " ".join(row["model"].split())
    return row if row["model"] else None


def reports(comments):
    # 一条评论可以包含说明和多台设备，仅提取带独立版本标题的报告块。
    for comment in comments:
        lines = (comment.get("body") or "").strip().splitlines()
        for i, line in enumerate(lines):
            if re.fullmatch(r"岛仔无线适配 v1(?:\s.*)?", line):
                yield comment, parse_block(lines[i:i + 4])


def summary(comments):
    groups, models = defaultdict(dict), defaultdict(set)
    invalid = 0
    for comment, row in reports(comments):
        author = (comment.get("user") or {}).get("id")
        if not row or not author:
            invalid += 1
            continue
        usb, name = row["usb"], row["model"].casefold()
        models[usb].add(name)
        key = (usb, name, row["route"], tuple(sorted(set(row["hid"]))))
        # 按原评论顺序处理，同账号、同设备特征保留最后一次反馈。
        groups[key][author] = (row, comment["id"])
    lines = ["## 无线设备反馈 · 待审核",
             f"有效 {sum(map(len, groups.values()))} 条，格式异常 {invalid} 条。反馈均来自用户自述。",
             "", "| USB | 型号 | 读取方式 | 正确 / 不准 / 未读到 / 未收录 | 处理 | 最近反馈 |",
             "|---|---|---|---|---|---|"]
    for (usb, name, route, hid), entries in sorted(groups.items()):
        counts = Counter(row["result"] for row, _ in entries.values())
        row, cid = max(entries.values(), key=lambda pair: pair[1])
        status = "待复核" if counts["ok"] else "待适配"
        if counts["wrong"] or counts["ok"] and counts["missing"]:
            status = "读数冲突" if counts["ok"] else "电量异常"
        if len(models[usb]) > 1:
            status += " · 共用编号"
        url = f"https://github.com/Renly1994/xiaotang-daozai/issues/267#issuecomment-{cid}"
        totals = " / ".join(str(counts[k]) for k in ("ok", "wrong", "missing", "unlisted"))
        lines.append(f"| {usb} | {row['model']} | {route} | {totals} | {status} | [v{row['version']}]({url}) |")
    return "\n".join(lines)


if __name__ == "__main__":
    pages = json.load(sys.stdin)
    print(summary(comment for page in pages for comment in page))
