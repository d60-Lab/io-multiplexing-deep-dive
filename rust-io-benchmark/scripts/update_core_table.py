#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""
update_core_table.py
将 rust-io-benchmark/summary.csv 渲染为 blog.md 顶部的“核心发现”性能对比表格，并用标记替换。

使用说明:
1. 在 blog.md 中（核心对比表位置）添加以下标记包裹区域（若尚未添加，脚本会自动查找并替换旧表格或插入）：
   <!-- CORE_TABLE_START -->
   | 模型 | 平均QPS | 相对差值(%) | 并发 | 场景 |
   | ---- | -------:| -----------:| ----:| ---- |
   | 阻塞IO | 152,006 | 0.00 | 1000 | 简单回显 |
   | kqueue | 153,041 | +0.68 | 1000 | 事件驱动 |
   | Tokio  | 159,912 | +5.19 | 1000 | 异步运行时 |
   <!-- CORE_TABLE_END -->

2. 运行脚本（默认相对路径）：
   python rust-io-benchmark/scripts/update_core_table.py

3. 可选参数：
   --csv <path>        指定 summary.csv 路径（默认: rust-io-benchmark/summary.csv）
   --blog <path>       指定 blog.md 路径（默认: blog.md）
   --concurrency N     覆盖“并发”列显示（默认: 自动推断或 1000）
   --dry-run           仅打印生成的新表，不修改文件
   --backup            修改前生成 blog.md.bak 备份
   --include-select    若需要包含 select/poll 行（默认不包含）
   --baseline <binary> 选择基线二进制（默认 blocking）

逻辑说明:
- 读取 summary.csv: 期望列头 name,binary,avg_qps,total_requests,peak_rss_kb
- 仅保留核心对比集合（默认: blocking, kqueue, tokio_server）
- 以 baseline 行的 avg_qps 为基线（阻塞IO），计算相对差值: (qps - baseline)/baseline * 100
- 输出格式与现有博客风格保持一致（千分位、两位小数、正值前加 '+'）
- 用标记 <!-- CORE_TABLE_START --> / <!-- CORE_TABLE_END --> 确定替换区域
- 若标记缺失，则尝试定位旧格式表（以表头 '| 模型 | 平均QPS' 开始）并替换；定位失败则在文件开头后一段（第一段落后）插入

注意:
- 若 summary.csv 中 avg_qps 字段为空或非数字，视为 0
- 若基线 QPS 为 0，则相对差值列输出 '-' 防止除零
- 脚本不会修改除标记区域外的内容
"""

from __future__ import annotations

import argparse
import csv
import os
import re
import sys
from typing import Dict, List, Optional, Tuple

CORE_START = "<!-- CORE_TABLE_START -->"
CORE_END = "<!-- CORE_TABLE_END -->"

DEFAULT_BINARIES = ["blocking", "kqueue", "tokio_server"]
SCENARIO_MAP = {
    "blocking": "简单回显",
    "kqueue": "事件驱动",
    "tokio_server": "异步运行时",
    "select_poll": "事件驱动",
    "realistic_blocking": "真实延迟阻塞",
    "realistic_kqueue": "事件循环阻塞",
}

MODEL_NAME_MAP = {
    "blocking": "阻塞IO",
    "kqueue": "kqueue",
    "tokio_server": "Tokio",
    "select_poll": "select/poll",
}


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description="更新 blog.md 中的核心性能对比表格")
    parser.add_argument(
        "--csv", default="rust-io-benchmark/summary.csv", help="summary.csv 路径"
    )
    parser.add_argument("--blog", default="blog.md", help="blog.md 路径")
    parser.add_argument(
        "--concurrency",
        type=int,
        default=None,
        help="覆盖表中 并发 列显示值（默认自动或 1000）",
    )
    parser.add_argument(
        "--dry-run", action="store_true", help="只打印生成表，不写入文件"
    )
    parser.add_argument(
        "--backup", action="store_true", help="写入前生成 blog.md.bak 备份"
    )
    parser.add_argument(
        "--include-select", action="store_true", help="包含 select/poll 行"
    )
    parser.add_argument(
        "--baseline", default="blocking", help="baseline 二进制名称（默认 blocking）"
    )
    return parser.parse_args()


def read_summary(csv_path: str) -> List[Dict[str, str]]:
    rows: List[Dict[str, str]] = []
    if not os.path.exists(csv_path):
        raise FileNotFoundError(f"未找到 summary.csv: {csv_path}")
    with open(csv_path, "r", encoding="utf-8") as f:
        reader = csv.DictReader(f)
        for r in reader:
            rows.append(r)
    return rows


def parse_qps(value: str) -> int:
    if not value:
        return 0
    v = value.replace(",", "").strip()
    if not v:
        return 0
    try:
        return int(float(v))
    except ValueError:
        return 0


def format_qps(v: int) -> str:
    return f"{v:,}"


def format_diff(v: float) -> str:
    # 0 => 0.00 ; positive => +X.XX ; negative => -X.XX
    if v == 0:
        return "0.00"
    sign = "+" if v > 0 else ""
    return f"{sign}{v:.2f}"


def build_core_table(
    summary_rows: List[Dict[str, str]],
    include_select: bool,
    baseline_binary: str,
    concurrency: Optional[int],
) -> str:
    target_binaries = list(DEFAULT_BINARIES)
    if include_select and "select_poll" not in target_binaries:
        target_binaries.insert(1, "select_poll")  # 插入在 blocking 后

    # 按既定顺序过滤
    filtered = [r for r in summary_rows if r.get("binary") in target_binaries]

    if not filtered:
        raise ValueError("在 summary.csv 中未找到核心对比所需的二进制行")

    # 找 baseline 行
    baseline_row = next(
        (r for r in filtered if r.get("binary") == baseline_binary), None
    )
    if baseline_row is None:
        # fallback: 第一行
        baseline_row = filtered[0]

    baseline_qps = parse_qps(baseline_row.get("avg_qps", "0"))
    rows_output: List[str] = []
    header = "| 模型 | 平均QPS | 相对差值(%) | 并发 | 场景 |"
    sep = "| ---- | -------:| -----------:| ----:| ---- |"
    rows_output.append(header)
    rows_output.append(sep)

    # 推断并发: 若 csv 的 name 中含并发数可解析，否则使用传入 concurrency 或默认 1000
    inferred_concurrency = concurrency if concurrency is not None else 1000

    for r in filtered:
        binary = r.get("binary", "")
        model_cn = MODEL_NAME_MAP.get(binary, binary)
        avg_qps_raw = r.get("avg_qps", "")
        qps_val = parse_qps(avg_qps_raw)
        diff_pct: str
        if baseline_qps <= 0:
            diff_pct = "-"  # 避免除零
        else:
            diff_pct = format_diff((qps_val - baseline_qps) * 100.0 / baseline_qps)
        scenario = SCENARIO_MAP.get(binary, "未知")
        rows_output.append(
            f"| {model_cn} | {format_qps(qps_val)} | {diff_pct} | {inferred_concurrency} | {scenario} |"
        )

    return "\n".join(rows_output)


def replace_core_region(blog_text: str, new_table: str) -> Tuple[str, bool]:
    """
    返回 (新的文本, 是否通过标记替换)
    """
    start_idx = blog_text.find(CORE_START)
    end_idx = blog_text.find(CORE_END)

    if start_idx != -1 and end_idx != -1 and end_idx > start_idx:
        # 定位到标记内部内容
        before = blog_text[: start_idx + len(CORE_START)]
        after = blog_text[end_idx:]
        # 在标记内部插入换行与表格
        updated = f"{before}\n{new_table}\n{after}"
        return updated, True

    # 标记不存在：尝试定位旧表格（以表头行开头）
    pattern = re.compile(
        r"(\| *模型 *\|.*?\n)(\| *----.*?\n)(?:\|.*?\n)+", re.MULTILINE
    )
    match = pattern.search(blog_text)
    if match:
        table_block = match.group(0)
        wrapped = f"{CORE_START}\n{new_table}\n{CORE_END}"
        updated = blog_text.replace(table_block, wrapped)
        return updated, False

    # 未找到表格：在文件前 300 行范围内寻找适合插入位置（第一段落结束后的空行）
    lines = blog_text.splitlines()
    insert_pos = None
    for i, line in enumerate(lines[:300]):
        if not line.strip():
            # 首个空行（跳过文件可能的标题后简介）
            insert_pos = i + 1
            break
    if insert_pos is None:
        insert_pos = 0
    wrapped = f"{CORE_START}\n{new_table}\n{CORE_END}\n"
    lines.insert(insert_pos, wrapped)
    return "\n".join(lines), False


def main():
    args = parse_args()
    try:
        summary_rows = read_summary(args.csv)
    except Exception as e:
        print(f"[错误] 读取 summary.csv 失败: {e}", file=sys.stderr)
        sys.exit(1)

    try:
        new_table = build_core_table(
            summary_rows,
            include_select=args.include_select,
            baseline_binary=args.baseline,
            concurrency=args.concurrency,
        )
    except Exception as e:
        print(f"[错误] 构建表格失败: {e}", file=sys.stderr)
        sys.exit(2)

    if args.dry_run:
        print("=== 生成的核心表格 ===")
        print(new_table)
        print("（dry-run，未修改 blog.md）")
        return

    if not os.path.exists(args.blog):
        print(f"[错误] 未找到 blog.md: {args.blog}", file=sys.stderr)
        sys.exit(3)

    try:
        with open(args.blog, "r", encoding="utf-8") as f:
            blog_text = f.read()
    except Exception as e:
        print(f"[错误] 读取 blog.md 失败: {e}", file=sys.stderr)
        sys.exit(4)

    updated_text, used_markers = replace_core_region(blog_text, new_table)

    if args.backup:
        backup_path = args.blog + ".bak"
        try:
            with open(backup_path, "w", encoding="utf-8") as f:
                f.write(blog_text)
            print(f"[信息] 已生成备份: {backup_path}")
        except Exception as e:
            print(f"[警告] 备份失败: {e}")

    try:
        with open(args.blog, "w", encoding="utf-8") as f:
            f.write(updated_text)
    except Exception as e:
        print(f"[错误] 写入 blog.md 失败: {e}", file=sys.stderr)
        sys.exit(5)

    if used_markers:
        print("[完成] 已在标记区域更新核心性能表格。")
    else:
        print("[完成] 已插入/替换核心性能表格，并添加标记。")
    print("表格内容如下：\n")
    print(new_table)


if __name__ == "__main__":
    main()
