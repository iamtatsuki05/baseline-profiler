#!/bin/sh
set -eu
input=$1
output=${2:-artifacts/silent-take.mp4}
ffmpeg -hide_banner -loglevel error -y -i "$input" -an -c:v libx264 -preset medium -crf 18 -pix_fmt yuv420p -movflags +faststart "$output"
python3 demo/verify.py --silent-take "$output"
ffmpeg -hide_banner -loglevel error -y -i "$output" -vf 'fps=1/10,scale=480:-1,tile=3x4' -frames:v 1 artifacts/video-contact-sheet.jpg
ffmpeg -hide_banner -loglevel error -i "$output" -f null -
