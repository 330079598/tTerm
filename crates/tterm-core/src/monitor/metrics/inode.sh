{ if command -v timeout >/dev/null 2>&1; then
  timeout 3 df -Pi 2>/dev/null
else
  df -Pi 2>/dev/null
fi || echo __TTERM_INODES_FAILED__; } | awk '
/^__TTERM_INODES_FAILED__$/ { print; next }
NR > 1 && $5 ~ /^[0-9]+%$/ {
  mount=$0
  for(i=1;i<=5;i++) sub(/^[[:space:]]*[^[:space:]]+[[:space:]]+/, "", mount)
  print "__TTERM_INODE__", $5, mount
}'
