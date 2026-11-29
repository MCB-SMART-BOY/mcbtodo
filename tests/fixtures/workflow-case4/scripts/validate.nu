let input = (open --raw $env.PROD_INPUT_JSON | from json)
let samples = ($input.data | from json)
let count = ($samples | length)
let sum = ($samples | math sum)
let valid = ($samples == [1 4 9 16] and $sum == 30)
let summary = if $valid {
    $"# Square-series experiment\n\nAs of ($input.as_of).\n($count) samples, sum of squares = ($sum).\n"
} else {
    $"Expected 4 square samples summing to 30, got ($count) summing to ($sum)."
}
print --no-newline $summary
{valid: $valid, summary: $summary} | to json --raw | save --force $env.PROD_OUTPUT_JSON
