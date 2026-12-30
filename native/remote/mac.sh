# Read-only macOS snapshot. No user arguments or file names are interpolated.
export LC_ALL=C LANG=C PATH=/usr/bin:/bin:/usr/sbin:/sbin
[ "$(uname -s)" = Darwin ] || exit 3
printf 'os=%s\n' "$(sw_vers -productVersion)"
printf 'name=%s\n' "$(scutil --get ComputerName 2>/dev/null || hostname -s)"
printf 'model=%s\n' "$(sysctl -n hw.model)"
printf 'chip=%s\n' "$(sysctl -n machdep.cpu.brand_string 2>/dev/null || uname -m)"
printf 'cores=%s\n' "$(sysctl -n hw.logicalcpu)"
printf 'ram=%s\n' "$(sysctl -n hw.memsize)"
sysctl -n kern.boottime | awk -v now="$(date +%s)" -F'[=,]' 'NF>=3 {printf "uptime=%.0f\n", now-$2}'
# The first top sample covers the time since boot. Use only the second CPU interval.
top -l 2 -s 1 -n 0 | awk '
/^CPU usage:/ {
 n++; idle=-1
 if ($7 ~ /^[0-9]+([.][0-9][0-9]?)?%$/ && $8=="idle") {
   idle=$7+0
   # Apple top prints hundredths without zero padding. Only disambiguate
   # a single digit when treating it as tenths makes the sum exceed 100%.
   if ($7 ~ /[.][0-9]%$/ && ($3+0)+($5+0)+idle>100.03)
     idle=int(idle)+(idle-int(idle))/10
 }
}
/^Processes:/ { processes=$2 }
END {
 if (n>=2 && idle>=0 && idle<=100) printf "cpu=%.2f\n",100-idle
 if (processes>0) printf "processes=%d\n",processes
}'
# Report actual free blocks, including the shared space on APFS. A failed
# reading must not become a zero (full disk) through awk coercion.
df -kP "$HOME" | awk '
 NR==2 && $2 ~ /^[0-9]+$/ && $4 ~ /^[0-9]+$/ && $2>0 && $4<=$2 {
   printf "disk=%.0f\nfree=%.0f\n",$2*1024,$4*1024
 }'
# top includes reclaimable cache in PhysMem and rounds it. Keep raw VM
# counters together, including the architecture-specific page size.
if counters=$(vm_stat 2>/dev/null); then
    printf '%s\n' "$counters"
fi
