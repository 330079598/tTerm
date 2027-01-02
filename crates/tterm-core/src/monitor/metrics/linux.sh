# Prints the host's metrics between __TTERM_*__ markers for
# monitor::metrics::parse_metrics_output. It runs under `sh -s` with the
# script on standard input, so everything happens inside collect_metrics,
# called with standard input from /dev/null: sh has read the whole script by
# then, and no command can swallow the rest of it.
#
# A missing tool or file leaves its section empty rather than failing the
# whole sample, so there is no `set -e`.
set -fu
PATH="$PATH:/sbin:/usr/sbin"

linux_metrics() {
  all_interfaces=0
  # Optional Linux diagnostics.
  # Read the total and cores from the same procfs snapshot.
  awk '
    /^cpu / {
      print "__TTERM_PROC_STAT__", $2, $3, $4, $5, $6, $7, $8, $9, $10, $11
      printf "__TTERM_PROC_STAT_CORES__ "
      next
    }
    /^cpu[0-9]+ / {
      printf "%s=%s,%s,%s,%s,%s,%s,%s,%s,%s,%s ", $1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11
      next
    }
    { exit }
    END { print "" }
  ' /proc/stat 2>/dev/null

  printf "__TTERM_MEMINFO__ "
  awk '
    /^(MemTotal|MemAvailable|MemFree|Buffers|Cached|SReclaimable|SwapTotal|SwapFree):/ {
      gsub(":", "", $1)
      printf "%s=%s ", $1, $2
    }
    END {
      printf "\n"
    }
  ' /proc/meminfo 2>/dev/null

  if read -r one five fifteen rest 2>/dev/null </proc/loadavg; then
    echo "__TTERM_LOADAVG__ $one $five $fifteen"
  fi
  if read -r uptime rest 2>/dev/null </proc/uptime; then
    echo "__TTERM_UPTIME__ ${uptime%%.*}"
  fi

  network_interface="$(ip -o route show default 2>/dev/null | awk 'NR == 1 { for (i = 1; i <= NF; i++) if ($i == "dev") { print $(i + 1); exit } }')"
  awk -v iface="$network_interface" -v all="$all_interfaces" '
    NR > 2 {
      sub(/:/, " ")
      if ($1 == "lo") next
      row=$1 " " $2 " " $10 " " $4 " " $12 " " $5 " " $13
      if (!first) first=row
      if (all && n++ < 128) print "__TTERM_NIC__", row
      if ($1 == iface) { main=row; if (!all) exit }
    }
    END { if (first) print "__TTERM_NETWORK__", main ? main : first }
  ' /proc/net/dev 2>/dev/null
}
