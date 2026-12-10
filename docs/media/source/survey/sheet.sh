#!/bin/sh
# Preview moments of a sheet as one contact sheet, without rendering the film:
#   ./sheet.sh sheet2-survey.html 1.5 5 9.5 13        (2 x 2)
#   ./sheet.sh sheet2-survey.html 1 4 8 12 16 20      (3 x 2)
# One time gives a single full-size frame. Prints the path of the picture,
# which goes to a temporary folder (or to $OUT if set).
set -e
here=$(cd "$(dirname "$0")" && pwd)
page="$1"; shift
dir=${OUT:-$(mktemp -d)}
mkdir -p "$dir"
rm -f "$dir"/t*.png
node "$here/render.mjs" "$here/$page" "$dir" --times "$(echo "$@" | tr ' ' ',')" >/dev/null
n=$#
if [ "$n" -eq 1 ]; then echo "$(ls "$dir"/t*.png)"; exit 0; fi
if [ "$n" -le 4 ]; then cols=2; else cols=3; fi
ffmpeg -v error -y -pattern_type glob -i "$dir/t*.png" \
  -vf "scale=960:-1:flags=lanczos,tile=${cols}x$(( (n + cols - 1) / cols )):padding=6:color=0x1D2738" -frames:v 1 -update 1 "$dir/sheet.png"
echo "$dir/sheet.png"
