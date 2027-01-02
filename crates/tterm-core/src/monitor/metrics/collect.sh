# What FreeBSD and macOS report the same way: the default route's interface
# and its counters, the file systems, and the clock for the uptime.
bsd_common_metrics() {
  interface="$(route -n get default 2>/dev/null | awk '$1 == "interface:" { print $2; exit }')"

  printf "__TTERM_PRIMARY_IP__ "
  if [ -n "$interface" ]; then
    ifconfig "$interface" 2>/dev/null | awk '$1 == "inet" { print $2; exit }'
  fi
  printf "\n"

  echo "__TTERM_NETSTAT_BEGIN__"
  if [ -n "$interface" ]; then
    netstat -ibn -I "$interface" 2>/dev/null
  fi
  echo "__TTERM_NETSTAT_END__"

  echo "__TTERM_DF_BEGIN__"
  df -P -k 2>/dev/null
  echo "__TTERM_DF_END__"

  echo "__TTERM_MOUNT_BEGIN__"
  mount 2>/dev/null
  echo "__TTERM_MOUNT_END__"

  printf "__TTERM_NOW__ "
  date +%s
}

freebsd_metrics() {
  echo "__TTERM_SYSCTL_BEGIN__"
  sysctl -i kern.cp_time kern.cp_times hw.pagesize hw.physmem \
    vm.stats.vm.v_page_count vm.stats.vm.v_free_count vm.stats.vm.v_inactive_count \
    vm.stats.vm.v_cache_count kstat.zfs.misc.arcstats.size kstat.zfs.misc.arcstats.c_min \
    vm.loadavg kern.boottime 2>/dev/null
  echo "__TTERM_SYSCTL_END__"

  echo "__TTERM_SWAPINFO_BEGIN__"
  swapinfo -k 2>/dev/null
  echo "__TTERM_SWAPINFO_END__"

  bsd_common_metrics
}

darwin_metrics() {
  echo "__TTERM_SW_VERS_BEGIN__"
  sw_vers 2>/dev/null
  echo "__TTERM_SW_VERS_END__"

  echo "__TTERM_SYSCTL_BEGIN__"
  sysctl hw.memsize hw.pagesize vm.loadavg kern.boottime vm.swapusage 2>/dev/null
  echo "__TTERM_SYSCTL_END__"

  echo "__TTERM_VM_STAT_BEGIN__"
  vm_stat 2>/dev/null
  echo "__TTERM_VM_STAT_END__"

  bsd_common_metrics

  # macOS keeps no CPU tick counters a shell can read, so iostat measures
  # the CPU over one second; top would do the same at almost a second of
  # CPU time per sample. It goes last, so the other values are not a
  # second older than the rest of the sample.
  echo "__TTERM_IOSTAT_BEGIN__"
  iostat -n 0 -c 2 -w 1 2>/dev/null
  echo "__TTERM_IOSTAT_END__"
}

collect_metrics() {
  echo "__TTERM_OS_RELEASE_BEGIN__"
  if [ -r /etc/os-release ]; then
    cat /etc/os-release
  fi
  echo "__TTERM_OS_RELEASE_END__"

  printf "__TTERM_UNAME__ "
  uname -srm 2>/dev/null

  case "$(uname -s 2>/dev/null)" in
    Linux) linux_metrics; linux_capacity ;;
    FreeBSD) freebsd_metrics ;;
    Darwin) darwin_metrics ;;
  esac
}

collect_metrics </dev/null
exit 0
