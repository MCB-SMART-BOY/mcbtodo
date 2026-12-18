let input = (open --raw $env.PROD_INPUT_JSON | from json)
let samples = (1..$input.sample_count | each {|n| $n * $n })
let data = ($samples | to json --raw)
print $"Square samples: ($data)"
{data: $data} | to json --raw | save --force $env.PROD_OUTPUT_JSON
