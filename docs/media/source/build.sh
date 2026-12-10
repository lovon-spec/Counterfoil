#!/bin/sh
# Rebuilds docs/media from the plate sources: one looping GIF per plate, and
# counterfoil-plates.mp4, all the plates in order as one film.
# Needs Node 22 or later, Google Chrome and ffmpeg. Run from anywhere.
# Pass plate names (e.g. plate2-pad) to rebuild only those GIFs.
set -e
here=$(cd "$(dirname "$0")" && pwd)
out=${OUT:-"$here/.."}
ALL="plate0-cover plate1-worlds plate2-pad plate3-seal plate4-making plate5-agree plate6-payment plate7-court"
PLATES=${*:-$ALL}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

for p in $PLATES; do
  node "$here/render.mjs" "$here/$p.html" "$work/$p"
  # One palette per plate, no dithering: flat colour compresses best.
  ffmpeg -v error -y -framerate 20 -i "$work/$p/f%04d.png" \
    -vf "scale=960:-1:flags=lanczos,palettegen=max_colors=256:stats_mode=full" "$work/$p-palette.png"
  ffmpeg -v error -y -framerate 20 -i "$work/$p/f%04d.png" -i "$work/$p-palette.png" \
    -lavfi "scale=960:-1:flags=lanczos[x];[x][1:v]paletteuse=dither=none:diff_mode=rectangle" \
    -loop 0 "$out/$p.gif"
  ls -l "$out/$p.gif"
done

if [ $# -eq 0 ]; then
  node "$here/film.mjs" "$work" "$out/counterfoil-plates.mp4" $ALL
  ls -l "$out/counterfoil-plates.mp4"
fi
