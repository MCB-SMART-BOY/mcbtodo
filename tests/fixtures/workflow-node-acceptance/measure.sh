set -eu
[[ ! -w "$PROD_INPUT_JSON" && ! -w /work ]]
input=$(<"$PROD_INPUT_JSON")
if [[ ! "$input" =~ ^\{\"samples\":([0-9]{1,2})\}$ ]]; then
    exit 22
fi
samples=${BASH_REMATCH[1]}
if ((samples == 0)); then
    exit 23
fi
total=$((samples * 3))
printf '{"total":%d}\n' "$total" > "$PROD_OUTPUT_JSON"
printf 'samples=%d total=%d\n' "$samples" "$total"
