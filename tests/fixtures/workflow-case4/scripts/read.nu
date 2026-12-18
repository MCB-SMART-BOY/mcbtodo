let input = (open --raw $env.PROD_INPUT_JSON | from json)
let config = ($input.config | from json)
if $config.experiment != "square-series" or $config.sample_count not-in [3 4] {
    error make {msg: "unexpected experiment configuration"}
}
print $"Pinned config: ($input.config)"
{sample_count: $config.sample_count, as_of: $config.as_of}
| to json --raw | save --force $env.PROD_OUTPUT_JSON
