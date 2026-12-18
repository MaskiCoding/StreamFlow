#!/bin/sh
set -eu
cd "$(dirname "$0")/.."

if [ "$#" -eq 0 ]; then
  set -- src tests
fi

files="$(find "$@" -name '*.rs' | sort)"
[ -n "$files" ] || exit 0

awk -v q="'" '
function is_ident(ch) { return ch ~ /[A-Za-z0-9_]/ }
function blank_literals(line,    out, i, n, ch, next_ch, j) {
  out = mode == "block" ? "/*" : ""
  i = 1
  n = length(line)
  while (i <= n) {
    ch = substr(line, i, 1)
    if (mode == "block") {
      if (substr(line, i, 2) == "/*") { depth++; i += 2; continue }
      if (substr(line, i, 2) == "*/") { if (--depth == 0) mode = ""; i += 2; continue }
      i++
      continue
    }
    if (mode == "str") {
      if (ch == "\\") { i += 2; continue }
      if (ch == "\"") { mode = ""; out = out "\"" }
      i++
      continue
    }
    if (mode == "raw") {
      if (ch == "\"" && substr(line, i + 1, raw_hashes) == raw_closer) {
        mode = ""
        out = out "\""
        i += 1 + raw_hashes
        continue
      }
      i++
      continue
    }
    if (substr(line, i, 2) == "//") return out substr(line, i)
    if (substr(line, i, 2) == "/*") { mode = "block"; depth = 1; out = out "/*"; i += 2; continue }
    if (ch == "\"") { mode = "str"; out = out "\""; i++; continue }
    if (ch == "r" && (i == 1 || !is_ident(substr(line, i - 1, 1)) || (substr(line, i - 1, 1) == "b" && (i == 2 || !is_ident(substr(line, i - 2, 1)))))) {
      j = i + 1
      while (substr(line, j, 1) == "#") j++
      if (substr(line, j, 1) == "\"") {
        raw_hashes = j - i - 1
        raw_closer = substr(line, i + 1, raw_hashes)
        mode = "raw"
        out = out "\""
        i = j + 1
        continue
      }
    }
    if (ch == q) {
      next_ch = substr(line, i + 1, 1)
      if (next_ch == "\\") {
        j = index(substr(line, i + 3), q)
        if (j > 0) { out = out q q; i = i + 3 + j; continue }
      } else if (substr(line, i + 2, 1) == q) {
        out = out q q
        i += 3
        continue
      }
    }
    out = out ch
    i++
  }
  return out
}
FNR == 1 { mode = "" }
{
  if (blank_literals($0) ~ /\/[\/*]/) {
    printf "%s:%d: %s\n", FILENAME, FNR, $0
    found = 1
  }
}
END { exit found }
' $files
