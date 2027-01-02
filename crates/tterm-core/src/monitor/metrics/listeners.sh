# List local TCP listeners only, without probing hosts or requesting process names.
ss_ok=0
if command -v ss >/dev/null 2>&1; then
  for family in 4 6; do
    if out="$(ss -nlt "-$family" 2>/dev/null)"; then
      ss_ok=1
      printf '%s\n' "$out" |
        awk -v family="$family" '$1=="LISTEN" {print "__TTERM_LISTEN__",family,$4; if (++n>=128) exit}'
    fi
  done
fi
if [ "$ss_ok" -eq 0 ] && [ -r /proc/net/tcp ]; then
  awk '$4=="0A" {print "__TTERM_TCP_HEX__", $2; if (++n>=128) exit}' /proc/net/tcp /proc/net/tcp6 2>/dev/null
fi
echo "__TTERM_LIST_END__"
