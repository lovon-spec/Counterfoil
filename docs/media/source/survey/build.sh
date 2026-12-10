#!/bin/sh
# Rebuilds the survey film, "What the locks stand on", into docs/media:
#   survey-film.mp4   the whole film with its score
#   survey-film.srt   the captions, with film times
#   survey-map.png    the full map as a poster
#   survey-clips/     each sheet as its own clip
# The source of every claim on the sheets is recorded in docs/survey-sources.md;
# change the two together.
# Needs Node 22 or later, Google Chrome and ffmpeg. Run from anywhere.
# Pass sheet names (e.g. sheet2-survey) to render only those again; the rest
# are taken from the work folder, which is kept between runs if WORK is set.
# CUT="sheet0-title sheet1-bet ..." cuts the film from a different list of
# sheets, for example a shorter version that leaves one out.
set -e
here=$(cd "$(dirname "$0")" && pwd)
out=${OUT:-"$here/../.."}
ALL=${CUT:-"sheet0-title sheet1-bet sheet2-survey sheet3-fallen sheet4-quantum sheet5-machines sheet6-odds sheet7-coins sheet8-floor"}
SHEETS=${*:-$ALL}
if [ -n "$WORK" ]; then work=$WORK; mkdir -p "$work"; else work=$(mktemp -d); trap 'rm -rf "$work"' EXIT; fi

# every sheet, three at a time
echo "$SHEETS" | tr ' ' '\n' | xargs -P "${JOBS:-3}" -I{} node "$here/render.mjs" "$here/{}.html" "$work/{}.mkv" --video
for s in $ALL; do [ -f "$work/$s.mkv" ] || { echo "missing $work/$s.mkv: render $s first"; exit 1; }; done

node "$here/cut.mjs" "$work" "$out/survey-film.mp4" --clips "$out/survey-clips" $ALL
if [ -f "$here/poster.html" ]; then
  node "$here/render.mjs" "$here/poster.html" "$work/poster" --times 0 >/dev/null
  cp "$work"/poster/t*.png "$out/survey-map.png"
fi
ls -l "$out/survey-film.mp4" "$out/survey-film.srt"
