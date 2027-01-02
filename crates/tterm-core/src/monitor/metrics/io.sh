# Count whole devices only, without partitions or stacked dm/md layers.
(
  set +f
  awk '
    BEGIN {
      for (i=1; i<ARGC-1; i++) {
        name=ARGV[i]
        sub(/^.*\//, "", name)
        devices[name]=1
        delete ARGV[i]
      }
    }
    NF >= 14 && ($3 in devices) && $3 !~ /^(loop|ram|zram|dm-|md[0-9])/ {
      print "__TTERM_IO__", $3, $4, $6, $8, $10, $7, $11, $13
    }
  ' /sys/block/* /proc/diskstats 2>/dev/null
)
