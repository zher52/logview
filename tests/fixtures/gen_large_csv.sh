#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Copyright (C) 2026 zher52
#
# 生成大 CSV 供性能测试使用（生成物仅供本地使用，不要提交）。
#
# 用法: ./tests/fixtures/gen_large_csv.sh [rows] [cols] [outfile]
#   默认: rows=200000, cols=20, outfile=tests/fixtures/large.csv
#
# 列名形如 col1..colN，单元格形如 r<行>c<列>，全部无需引号，生成速度快。

set -euo pipefail

rows="${1:-200000}"
cols="${2:-20}"
out="${3:-tests/fixtures/large.csv}"

case "$rows" in
  ''|*[!0-9]*) echo "rows 必须是非负整数: $rows" >&2; exit 2 ;;
esac
case "$cols" in
  ''|*[!0-9]*) echo "cols 必须是非负整数: $cols" >&2; exit 2 ;;
esac

mkdir -p "$(dirname "$out")"

awk -v rows="$rows" -v cols="$cols" 'BEGIN {
  for (c = 1; c <= cols; c++) {
    printf "%s%s", (c == 1 ? "" : ","), "col" c
  }
  printf "\n"
  for (r = 1; r <= rows; r++) {
    for (c = 1; c <= cols; c++) {
      printf "%s%s", (c == 1 ? "" : ","), "r" r "c" c
    }
    printf "\n"
  }
}' > "$out"

size=$(wc -c < "$out" | tr -d '[:space:]')
printf '已生成 %s（%s 行 x %s 列，%s 字节）\n' "$out" "$rows" "$cols" "$size"
