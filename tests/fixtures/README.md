# CSV/TSV 测试夹具

本目录用于 CSV/TSV 文档视图的解析测试。所有夹具均为**手工构造的小样本**，除
`gb18030.csv` 与 `bom_utf16le.csv` 外都是合法 UTF-8，行尾为 LF（除非下表另注）。

| 文件 | 编码 | 分隔符 | 行尾 | 覆盖的边界情况 |
|---|---|---|---|---|
| `quoted.csv` | UTF-8 | `,` | LF | 引号内逗号、转义双引号 `""`、引号内换行（多行记录）、空字段、数值列；验收用例 `cargo run -- tests/fixtures/quoted.csv` |
| `simple.csv` | UTF-8 | `,` | LF | 最普通的 `time,level,source,message` 四列，无引号 |
| `semicolon.csv` | UTF-8 | `;` | LF | 分隔符自动识别为分号 |
| `pipe.csv` | UTF-8 | `\|` | LF | 扩展名为 `.csv` 但实际是管道分隔，验证按内容识别 |
| `sample.tsv` | UTF-8 | `\t` | LF | 制表符分隔；含带逗号的字段与带引号的字段，证明制表符才是分隔符 |
| `crlf.csv` | UTF-8 | `,` | CRLF | 引号字段内嵌 CRLF |
| `cr_only.csv` | UTF-8 | `,` | CR (0x0D) | 仅用裸 CR 作行尾 |
| `bom_utf8.csv` | UTF-8 + BOM | `,` | LF | 文件头 `EF BB BF`；含中文 `中文测试` |
| `bom_utf16le.csv` | UTF-16LE + BOM | `,` | LF（UTF-16LE 字节序） | 文件头 `FF FE`，整体 UTF-16LE 编码 |
| `ragged.csv` | UTF-8 | `,` | LF | 字段数不齐：2 字段、6 字段、正常 4 字段、行尾空字段，以及中间的空行 |
| `single_column.csv` | UTF-8 | `,` | LF | 只有一列时的退化情况 |
| `empty.csv` | —（0 字节） | — | — | 完全空文件 |
| `header_only.csv` | UTF-8 | `,` | 无结尾换行 | 只有表头 `a,b,c`，且无尾随换行 |
| `no_header.csv` | UTF-8 | `,` | LF | 纯数字数据、无表头，用于表头探测 |
| `duplicate_headers.csv` | UTF-8 | `,` | LF | 重复列名 `id,name,name,id` |
| `gb18030.csv` | GB18030（**非 UTF-8**，无 BOM） | `,` | LF | 非 UTF-8 编码回退，表头 `编号,名称,备注` |

## 大文件生成脚本

`gen_large_csv.sh` 用于本地性能测试，**生成物不要提交**（`large.csv` 已由默认路径约定为本地文件）。

```bash
./tests/fixtures/gen_large_csv.sh [rows] [cols] [outfile]
# 默认: rows=200000  cols=20  outfile=tests/fixtures/large.csv
./tests/fixtures/gen_large_csv.sh 5 4 /tmp/smoke.csv   # 小规模冒烟
```

- 使用 `awk` 流式写出，无需引号，速度较快。
- 完成后打印输出路径、行列数与字节大小。
- 默认的 200000 × 20 体积较大且耗时较长，CI 不应执行默认参数。
