# Only send a bounded ranking, never arguments or environment variables.
echo "__TTERM_RANK__ SORT_FIELD"
LC_ALL=C ps -e -o pid=,pcpu=,rss=,comm= --sort=-SORT_FIELD 2>/dev/null |
  head -n 10 | awk '{print "__TTERM_PROCESS__", substr($0,1,128)}'
