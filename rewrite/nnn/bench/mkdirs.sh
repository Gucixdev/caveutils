#!/usr/bin/env bash
# mkdirs.sh: make the flat test directories dirs/N (N empty files, file_NNNNNNN.txt) that bench.py reads; skips those that exist.
mkdir -p "$(dirname "$0")/dirs" && cd "$(dirname "$0")/dirs" || exit 2
for n in 1000 50000 300000; do
  [ -d $n ] && continue
  mkdir $n && cd $n && seq -f 'file_%07g.txt' 1 $n | xargs -n 5000 touch && cd ..
  echo "$n: $(ls $n | wc -l) files"
done
