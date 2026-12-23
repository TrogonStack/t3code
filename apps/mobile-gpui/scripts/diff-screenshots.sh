#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
Usage: diff-screenshots.sh [options] REFERENCE CAPTURE OUTPUT

Compares PNG files that have the same name in REFERENCE and CAPTURE.

  OUTPUT/side-by-side/NAME.png  reference on the left, capture on the right
  OUTPUT/heatmap/NAME.png       difference per pixel, black (equal) to white; masks are gray
  OUTPUT/summary.tsv            every file, problems first, then the largest difference first

Options:
  --mask-top PX        ignore the top PX pixels (the status bar is 186 at 1320x2868)
  --mask X,Y,W,H       ignore a rectangle in pixels; repeat for more
  --tolerance PERCENT  ignore channel differences up to PERCENT (default 0)

Exit status: 0 when every pair was compared, 1 when a pair has different sizes,
2 for bad input. Files with no partner are reported and do not change the status.
EOF
}

fail() {
  echo "diff-screenshots: $*" >&2
  exit 2
}

number='^[0-9]+$'
tolerance=0
top=0
rectangles=()
while [[ $# -gt 0 ]]; do
  case "$1" in
    --mask-top)
      [[ "${2:-}" =~ $number ]] || fail "--mask-top needs a whole number of pixels"
      top=$2
      shift 2
      ;;
    --mask)
      [[ "${2:-}" =~ ^[0-9]+,[0-9]+,[1-9][0-9]*,[1-9][0-9]*$ ]] || fail "--mask needs X,Y,W,H"
      rectangles+=("$2")
      shift 2
      ;;
    --tolerance)
      [[ "${2:-}" =~ ^[0-9]+(\.[0-9]+)?$ ]] || fail "--tolerance needs a percentage"
      tolerance=$2
      shift 2
      ;;
    -h | --help)
      usage
      exit 0
      ;;
    -*) fail "unknown option $1" ;;
    *) break ;;
  esac
done
[[ $# -eq 3 ]] || {
  usage >&2
  exit 2
}
command -v magick >/dev/null || fail "ImageMagick (magick) is not installed"
reference=$1
capture=$2
output=$3
for folder in "$reference" "$capture"; do
  [[ -d "$folder" ]] || fail "$folder is not a folder"
done
if [[ -d "$output" ]] && [[ -n "$(ls -A "$output")" ]]; then
  [[ -f "$output/summary.tsv" ]] || fail "$output is not empty and holds no earlier summary.tsv"
  rm -rf "$output/side-by-side" "$output/heatmap" "$output/summary.tsv"
fi
mkdir -p "$output/side-by-side" "$output/heatmap"

draw=()
[[ $top -eq 0 ]] || draw+=(-draw "rectangle 0,0 99999,$((top - 1))")
for rectangle in ${rectangles[@]+"${rectangles[@]}"}; do
  IFS=, read -r x y w h <<<"$rectangle"
  draw+=(-draw "rectangle $x,$y $((x + w - 1)),$((y + h - 1))")
done

names() {
  find "$1" -maxdepth 1 -type f -name '*.png' -exec basename {} \; | sort
}

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
rows=$work/rows.tsv
: >"$rows"
magick -size 1x64 gradient:'#000000-#5b1a8c' gradient:'#5b1a8c-#e8402a' \
  gradient:'#e8402a-#ffd23f' gradient:'#ffd23f-#ffffff' -append "$work/ramp.mpc"

pairs=0
mismatched=0
unpaired=0
mask_size=
while IFS= read -r name; do
  if [[ ! -f "$reference/$name" || ! -f "$capture/$name" ]]; then
    unpaired=$((unpaired + 1))
    missing=capture
    [[ -f "$reference/$name" ]] || missing=reference
    printf '1\t0\t-\t-\tno %s\t%s\n' "$missing" "$name" >>"$rows"
    continue
  fi
  pairs=$((pairs + 1))
  size=$(magick identify -format '%wx%h' "$reference/$name")
  other=$(magick identify -format '%wx%h' "$capture/$name")
  if [[ "$size" != "$other" ]]; then
    mismatched=$((mismatched + 1))
    echo "diff-screenshots: size mismatch: $name is $size in the reference and $other in the capture" >&2
    printf '2\t0\t-\t-\tsize mismatch %s and %s\t%s\n' "$size" "$other" "$name" >>"$rows"
    continue
  fi
  if [[ "$mask_size" != "$size" ]]; then
    magick -size "$size" xc:white -fill black ${draw[@]+"${draw[@]}"} "$work/keep.mpc"
    compared=$(magick "$work/keep.mpc" -precision 15 -format '%[fx:mean*w*h]' info:)
    mask_size=$size
  fi

  magick \( "$reference/$name" -background black -alpha remove -alpha off \) \
    \( "$capture/$name" -background black -alpha remove -alpha off \) \
    -compose difference -composite -separate -evaluate-sequence max \
    "$work/keep.mpc" -compose multiply -composite "$work/delta.mpc"
  changed=$(magick "$work/delta.mpc" -threshold "$tolerance%" -precision 15 -format '%[fx:mean*w*h]' info:)
  magick "$work/delta.mpc" -evaluate pow 0.5 "$work/ramp.mpc" -clut \
    \( -size "$size" xc:'#808080' \) \( "$work/keep.mpc" -negate \) -compose over -composite \
    "$output/heatmap/$name"
  magick "$reference/$name" \( -size "24x${size#*x}" xc:'#808080' \) "$capture/$name" +append \
    "$output/side-by-side/$name"
  awk -v changed="$changed" -v compared="$compared" -v name="$name" 'BEGIN {
    percent = compared > 0 ? 100 * changed / compared : 0
    printf "0\t%.6f\t%.4f%%\t%d\tcompared\t%s\n", percent, percent, changed + 0.5, name
  }' >>"$rows"
done < <({
  find "$reference" -maxdepth 1 -type f -name '*.png' -exec basename {} \;
  find "$capture" -maxdepth 1 -type f -name '*.png' -exec basename {} \;
} | sort -u)

{
  printf 'different\tpixels\tresult\tfile\n'
  sort -t "$(printf '\t')" -k1,1nr -k2,2nr -k6,6 "$rows" | cut -f3-
} >"$output/summary.tsv"
column -t -s "$(printf '\t')" "$output/summary.tsv"
echo
echo "$((pairs - mismatched)) compared, $mismatched with different sizes, $unpaired with no partner"
echo "Written to $output"
[[ $pairs -gt 0 ]] || fail "no file name appears in both folders"
[[ $mismatched -eq 0 ]] || exit 1
