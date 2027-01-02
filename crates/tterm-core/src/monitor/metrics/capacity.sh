# A stalled mount should not block the next CPU sample indefinitely.
bounded_df() {
  if command -v timeout >/dev/null 2>&1; then timeout 3 df "$@"; else df "$@"; fi
}

linux_capacity() {
  if [ "${monitor_root:-1}" = 1 ]; then
    printf "__TTERM_PRIMARY_IP__ "
    (
      ip -o -4 route get 1.1.1.1 2>/dev/null | awk '
        {
          for (i = 1; i <= NF; i++) {
            if ($i == "src") {
              print $(i + 1)
              exit
            }
          }
        }
      '

      hostname -I 2>/dev/null | awk '
        {
          for (i = 1; i <= NF; i++) {
            if ($i !~ /^127\./ && $i !~ /^169\.254\./) {
              print $i
              exit
            }
          }
        }
      '

      ip -o -4 addr show scope global 2>/dev/null | awk '
        {
          split($4, parts, "/")
          print parts[1]
          exit
        }
      '
    ) | awk 'NF { print; exit }'
    printf "\n"

    printf "__TTERM_DF_ROOT__ "
    bounded_df -P -k / 2>/dev/null | awk 'NR == 2 { print $2, $3, $4, $5, $6 } END { if (NR < 2) print "" }'
  fi
  [ "${monitor_list:-1}" = 1 ] || return 0
  echo "__TTERM_DISKS_BEGIN__"
  # A timed-out df may already have printed part of the list.
  { bounded_df -P -k -T 2>/dev/null && echo __TTERM_DISKS_OK__ || echo __TTERM_DISKS_FAILED__; } | awk '
    /^__TTERM_DISKS_(OK|FAILED)__$/ { print; next }
    NR > 1 {
      type = $2
      if (type ~ /^(tmpfs|devtmpfs|overlay|squashfs|proc|sysfs|cgroup|cgroup2|pstore|securityfs|debugfs|tracefs|configfs|fusectl|mqueue|hugetlbfs|ramfs|autofs|binfmt_misc|rpc_pipefs|nsfs)$/) {
        next
      }
      mount = $0
      for (i = 1; i <= 6; i++) sub(/^[[:space:]]*[^[:space:]]+[[:space:]]+/, "", mount)
      printf "%s\t%s\t%s\t%s\t%s\t%s\t%s\n", $1, type, $3, $4, $5, $6, mount
    }
  '
  echo "__TTERM_DISKS_END__"

}
