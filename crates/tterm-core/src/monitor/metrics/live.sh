# Measure a short window on the host. No per-process counters cross the SSH connection.
live_rank() {
  # Minimal containers (Alpine/BusyBox) often omit getconf; fall back to
  # standard Linux HZ=100 and KernelPageSize from procfs or 4096 bytes.
  ticks="$(getconf CLK_TCK 2>/dev/null || echo 100)"
  pages="$(getconf PAGESIZE 2>/dev/null || awk '/^KernelPageSize:/ {print $2 * 1024; exit}' /proc/self/smaps 2>/dev/null || true)"
  [ -n "$pages" ] || pages=4096
  LC_ALL=C awk -v hz="$ticks" -v page="$pages" -v order=SORT_FIELD '
    function uptime(    line) {
      if ((getline line < "/proc/uptime") <= 0) return 0
      close("/proc/uptime")
      return line+0
    }
    function scan(second,    cmd,pid,file,line,n,key,count,used,delta,cpu,rss,name,score,i,j,idx) {
      cmd="ls -1 /proc"
      while ((cmd | getline pid)>0) {
        if (pid !~ /^[0-9]+$/) continue
        if (++count>4096) {close(cmd);return 0}
        pids[count]=pid
      }
      close(cmd)
      # On a large host use the fallback before opening thousands of stat files.
      for (idx=1;idx<=count;idx++) {
        pid=pids[idx]
        file="/proc/" pid "/stat"
        n=(getline line < file)
        close(file)
        if (n<=0 || line !~ /^[0-9]+ \(.*\) /) continue
        name=line
        sub(/^[0-9]+ \(/,"",name)
        match(name,/^.*\) /)
        name=substr(name,1,RLENGTH-2)
        sub(/^.*\) /,"",line)
        if (split(line,f," ")<22) continue
        key=pid ":" f[20]
        used=f[12]+f[13]
        if (!second) {start[key]=used; continue}
        if (!(key in start) || used<start[key]) continue
        cpu=100*(used-start[key])/(hz*elapsed)
        rss=f[22]*page/1024
        score=(order=="rss" ? rss : cpu)
        if (10 in scores && score<=scores[10]) continue
        for (i=1;i<10 && i in scores && scores[i]>=score;i++) {}
        for (j=9;j>=i;j--) if (j in scores) {scores[j+1]=scores[j]; rows[j+1]=rows[j]}
        scores[i]=score
        gsub(/[[:cntrl:]]/,"?",name)
        rows[i]=sprintf("%s %.1f %.0f %s",pid,cpu,rss,substr(name,1,64))
      }
      return count>0
    }
    BEGIN {
      if (hz<=0 || page<=0) exit 1
      before=uptime()
      if (!before || !scan(0) || system("sleep 0.25")!=0) exit 1
      elapsed=uptime()-before
      if (elapsed<=0 || !scan(1) || !(1 in rows)) exit 1
      print "__TTERM_LIVE__ 1"
      print "__TTERM_RANK__",order
      for(i=1;i<=10 && i in rows;i++) print "__TTERM_PROCESS__",rows[i]
    }
  ' 2>/dev/null
}
live_rank || {
