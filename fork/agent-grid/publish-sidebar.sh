#!/bin/sh

section=$1
shift
case "$section" in
    shortcut) [ -n "${SHORTCUT_API_TOKEN:-}" ] || exit 0 ;;
    artifacts|mrs) ;;
    *) exit 2 ;;
esac

state_dir="${XDG_STATE_HOME:-$HOME/.local/state}/hurdur-sidebar/grid"
if ! mkdir -p "$state_dir" || ! pending=$(mktemp "$state_dir/.$section.XXXXXX"); then
    exec "$@"
fi
trap 'rm -f "$pending"' EXIT
trap 'exit 143' TERM
trap 'exit 130' INT

"$@" >"$pending"
status=$?
cat "$pending"
[ "$status" -eq 0 ] || exit "$status"

if [ "$(wc -c <"$pending")" -le 262144 ] && jq -Rse '
    split("\n") | map(select(test("\\S"))) |
    length == 0 or any(.[]; try (fromjson |
      type == "object" and (.url | . == null or type == "string") and
      (.lines | type == "array" and length > 0 and
        all(.[]; type == "array" and all(.[]; type == "object" and
          (.text | type == "string") and (.color | . == null or type == "string") and
          (if has("bold") then (.bold | type == "boolean") else true end)))))
      catch false)
' "$pending" >/dev/null; then
    mv -f "$pending" "$state_dir/$section.jsonl" || :
fi
exit 0
