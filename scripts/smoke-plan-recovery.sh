#!/usr/bin/env bash
# Stop this disposable daemon after a real plan rename, never the user's daemon.
set -euo pipefail
for tool in cc mcb mcbtodo-daemon jq; do command -v "$tool" >/dev/null; done
dir=$(mktemp -d /tmp/mcb-recover.XXXXXXXX)
export HOME=$dir XDG_CONFIG_HOME=$dir/config XDG_DATA_HOME=$dir/data XDG_CACHE_HOME=$dir/cache XDG_STATE_HOME=$dir/state
cd "$dir"
stop() {
  if [[ -n ${server:-} ]];then kill "$server" 2>/dev/null || true;wait "$server" || :;server="";fi
}
cleanup() {
  stop
  if [[ $dir == /tmp/mcb-recover.???????? ]];then rm -rf -- "$dir";fi
}
trap cleanup EXIT
cat > interrupt.c <<'C'
#define _GNU_SOURCE
#include <unistd.h>
#include <string.h>
#include <dlfcn.h>
#include <fcntl.h>
#include <stdarg.h>
#include <stdatomic.h>
int open64(const char *path,int flags,...){
    static atomic_int stages;
    int (*real_open)(const char *,int,...)=dlsym(RTLD_NEXT,"open64");
    mode_t mode=0;
    if(flags & O_CREAT || (flags & O_TMPFILE)==O_TMPFILE) {
        va_list args;
        va_start(args,flags);
        mode=va_arg(args,mode_t);
        va_end(args);
    }
    // Staging is done. The owner opens each stage for its final byte check
    // immediately before replacing the target. Stop on the second one.
    if(strstr(path,"/units/.mcbtodo-plan-") && (flags&O_ACCMODE)==O_RDONLY &&
       !access(".mcbtodo/vault/.mcbtodo-plan.pending",F_OK) &&
       atomic_fetch_add(&stages,1)==1) _exit(73);
    return real_open(path,flags,mode);
}
C
cc -Wall -Werror -shared -fPIC interrupt.c -ldl -o interrupt.so
mcb init >/dev/null
start(){
  if [[ ${1:-} == interrupt ]];then
    LD_PRELOAD="$dir/interrupt.so" mcbtodo-daemon >>daemon.log 2>&1 &
  else
    mcbtodo-daemon >>daemon.log 2>&1 &
  fi
  server=$!
  for i in {1..100}; do if mcb next --ids >/dev/null 2>&1;then return;fi;sleep .06;done
  tail -12 daemon.log >&2;exit 1
}
start
a=$(mcb add Draft --ids)
b=$(mcb add Proof --ids)
c=$(mcb add Send --after "$a" --ids)
vault="$dir/.mcbtodo/vault"
fingerprint(){
  find "$vault/projects" -name '*.md' -print0 | sort -z | xargs -0 sha256sum
}
fingerprint >before
mcb plan draft --schedule "$a" 2026-12-19T09:00 10:00 --schedule "$b" 2026-12-19T10:00 11:00 --due "$c" 2026-12-21 --json >draft
id=$(jq -er '.id' draft)
show(){ mcb plan show "$id" --json; }
interrupt(){
  stop
  start interrupt
  local code=0
  mcb plan "$1" "$id" --proof "$2" >reply 2>err || code=$?
  [[ $code == 7 && ! -s reply && -f "$vault/.mcbtodo-plan.pending" ]] || { cat err;exit 1; }
  code=0
  wait "$server" || code=$?
  server=""
  [[ $code == 73 ]]
  echo "Stopped daemon during $1. Client reported $(head -1 err)"
}
interrupt apply "$(jq -er '.proof' draft)"
fingerprint >partial
[[ $(comm -23 <(sort before) <(sort partial)|wc -l) == 1 ]]
if mcb validate >/dev/null 2>&1;then echo 'Partial publication was readable';exit 1;fi
# Lose an unpublished stage as well. Recovery must use the approved private image.
find "$vault/projects" -name '.mcbtodo-plan-*' -delete
start
show | jq -e '.status=="applied" and .issues==[]' >/dev/null
[[ ! -f "$vault/.mcbtodo-plan.pending" ]]
mcb workbench --date 2026-12-19 --json | jq -e '.timeline|length==2' >/dev/null
mcb show "$c" --json | jq -e '.data.item.deadline.value=="2026-12-21"' >/dev/null
echo "Restart finished all three edits, including missing stages."
fingerprint >applied
interrupt undo "$(show | jq -er '.proof')"
fingerprint >partial
[[ $(comm -23 <(sort applied) <(sort partial)|wc -l) == 1 ]]
# An unrelated editor races recovery. No additional file can be replaced.
untouched=$(comm -12 <(sort partial) <(sort applied) |grep '/units/'|head -1|cut -d' ' -f3-)
cp "$untouched" original
printf '\nExternal note\n' >>"$untouched"
fingerprint >conflicted
if mcb vault recover-plan >reply 2>err;then echo 'Overwrote external edit';exit 1;fi
grep -q 'conflict' err
fingerprint |cmp - conflicted
echo "Divergent Markdown blocked undo recovery without replacing another file."
# Resolve only the artificial conflict in this test workspace, then restart.
cp original "$untouched"
start
show | jq -e '.status=="undone"' >/dev/null
fingerprint | cmp - before
mcb vault recover-plan |jq -e '.recovered==false' >/dev/null
mcb validate
echo "Undo recovery restored every original byte. Repeated recovery had nothing to do."
