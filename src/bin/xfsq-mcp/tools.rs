use crate::{
    Fault, fault,
    policy::{Limits, Policy},
};
use rmcp::model::{Tool, ToolAnnotations};
use serde_json::{Value, json};
use xpath_over_fs::{
    ATTRIBUTE_NAMES, CompiledQuery, ENTRY_KINDS, function_names, structured::Diagnostic,
};

pub fn describe(policy: &Policy) -> Value {
    json!({
        "version":1,"profile":"filesystem-xpath-1.0",
        "workspaces":policy.roots.keys().collect::<Vec<_>>(),
        "excluded_names":policy.exclude,"limits":policy.limits,"node_kinds":ENTRY_KINDS,"attributes":ATTRIBUTE_NAMES,
        "functions":function_names().collect::<Vec<_>>(),
        "axes":["self","child","attribute","descendant","descendant-or-self","following-sibling",
                "parent","ancestor","ancestor-or-self","preceding-sibling"],
        "operators":["=","!=","<","<=",">",">=","and","or","+","-","*","div","mod","|"],
        "exclusions":["file contents","writes","variables","namespaces","following","preceding","text()","skip policy"],
        "examples":["//directory[file[@extension='pdf']]","count(//file)","sum(//file/@size)",
            "//file[@extension='rs']/ancestor::directory[file[@name='Cargo.toml']][1]"]
    })
}

fn tool(
    name: &'static str,
    description: &'static str,
    input: Value,
    output: Value,
    defs: &Value,
) -> Tool {
    let mut tool = Tool::new(name, description, input.as_object().unwrap().clone())
        .with_annotations(
            ToolAnnotations::new()
                .read_only(true)
                .destructive(false)
                .open_world(false),
        );
    let schema = json!({"type":"object","$defs":defs,"oneOf":[output,{
        "required":["version","error"],"additionalProperties":false,
        "properties":{"version":{"const":1},"error":{"oneOf":[{"$ref":"#/$defs/diagnostic"},
            {"type":"object","required":["code","message"],"additionalProperties":false,
            "properties":{"code":{"enum":["input","workspace","cursor","busy","timeout","worker","query_limit",
                "result_limit","retention_limit","response_limit"]},"message":{"type":"string"}}}]}}
    }]});
    tool.output_schema = Some(schema.as_object().unwrap().clone().into());
    tool
}

pub fn list(policy: &Policy) -> Value {
    let mut defs = serde_json::from_str::<Value>(include_str!("../../../docs/xfsq-v1.schema.json"))
        .unwrap()["$defs"]
        .take();
    let result_defs = defs.clone();
    for key in ["result", "node", "identity"] {
        defs.as_object_mut().unwrap().remove(key);
    }
    let mut fields =
        json!({"version":{"const":1},"profile":{"type":"string"},"limits":{"type":"object"}});
    for key in [
        "workspaces",
        "excluded_names",
        "node_kinds",
        "attributes",
        "functions",
        "axes",
        "operators",
        "exclusions",
        "examples",
    ] {
        fields[key] = json!({"type":"array","items":{"type":"string"}});
    }
    let describe = tool(
        "fs_describe",
        "List the filesystem XPath profile, workspace IDs and effective limits.",
        json!({"type":"object","properties":{},"additionalProperties":false}),
        json!({"properties":fields,"required":fields.as_object().unwrap().keys().collect::<Vec<_>>(),"additionalProperties":false}),
        &defs,
    );
    let xpath = json!({"type":"string","maxLength":policy.limits.query_bytes,
        "description":format!("XPath limited to {} UTF-8 bytes. maxLength counts characters.",policy.limits.query_bytes)});
    let validate = tool(
        "fs_validate",
        "Compile metadata XPath without accessing any workspace.",
        json!({"type":"object","properties":{"xpath":xpath},"required":["xpath"],"additionalProperties":false}),
        json!({"required":["version","valid"],"properties":{"version":{"const":1},"valid":{"const":true}},"additionalProperties":false}),
        &defs,
    );
    let l = policy.limits;
    // Without this hint a hidden child could make a folder look empty.
    let description = if policy.exclude.is_empty() {
        "Run strict metadata XPath in one configured workspace. Continue with the cursor alone."
    } else {
        "Run strict metadata XPath in one configured workspace. Continue with the cursor alone. \
         The host hides some names, listed as excluded_names by fs_describe."
    };
    let query = tool(
        "fs_query",
        description,
        json!({"type":"object","properties":{
            "workspace":{"type":"string","minLength":1,"maxLength":64},"xpath":xpath,
            "max_entries":{"type":"integer","minimum":0,"maximum":l.max_entries},
            "max_depth":{"type":"integer","minimum":0,"maximum":l.max_depth},
            "page_size":{"type":"integer","minimum":1,"maximum":l.page_size},
            "cursor":{"type":"string","pattern":"^[a-f0-9]{32}$"}},
            "additionalProperties":false,
            "oneOf":[{"required":["workspace","xpath"],"not":{"required":["cursor"]}},
                     {"required":["cursor"],"maxProperties":1}]}),
        json!({"required":["version","result","complete"],"additionalProperties":false,
            "properties":{"version":{"const":1},"result":{"$ref":"#/$defs/result"},"complete":{"type":"boolean"},
                "cursor":{"type":"string","pattern":"^[a-f0-9]{32}$"}},
            "if":{"properties":{"complete":{"const":true}}},"then":{"not":{"required":["cursor"]}},
            "else":{"required":["cursor"]}}),
        &result_defs,
    );
    json!({"tools":[describe,validate,query],"ttlMs":0,"cacheScope":"private"})
}

pub fn compile(xpath: &str) -> Result<CompiledQuery, Fault> {
    CompiledQuery::compile(xpath).map_err(|e| json!(Diagnostic::from(&e)))
}

pub enum Action<'a> {
    Answer(Value),
    Resume(&'a str),
    Query(&'a str, &'a str, Limits),
}

pub fn action<'a>(name: &str, args: &'a Value, policy: &Policy) -> Result<Action<'a>, Fault> {
    let obj = args.as_object().ok_or_else(|| fault("input"))?;
    if name == "fs_describe" && obj.is_empty() {
        return Ok(Action::Answer(describe(policy)));
    }
    if name == "fs_query"
        && obj.len() == 1
        && let Some(token) = args["cursor"].as_str()
    {
        return Ok(Action::Resume(token));
    }
    let xpath = args["xpath"].as_str().ok_or_else(|| fault("input"))?;
    let mut limits = policy.limits;
    if xpath.len() > limits.query_bytes {
        return Err(fault("query_limit"));
    }
    if name == "fs_validate" && obj.len() == 1 {
        compile(xpath)?;
        return Ok(Action::Answer(json!({"version":1,"valid":true})));
    }
    if name != "fs_query" {
        return Err(fault("input"));
    }
    let workspace = args["workspace"].as_str().ok_or_else(|| fault("input"))?;
    if !policy.roots.contains_key(workspace) {
        return Err(fault("workspace"));
    }
    for (field, value) in obj {
        let bound = match field.as_str() {
            "workspace" | "xpath" => continue,
            "max_depth" => &mut limits.max_depth,
            "max_entries" => &mut limits.max_entries,
            "page_size" => &mut limits.page_size,
            _ => return Err(fault("input")),
        };
        // JSON Schema integers include 1.0 and 1e0. All supported host
        // ceilings are exactly representable. Check before converting.
        let n = value.as_f64().ok_or_else(|| fault("input"))?;
        let minimum = if field == "page_size" { 1.0 } else { 0.0 };
        if n.fract() != 0.0 || !(minimum..=*bound as f64).contains(&n) {
            return Err(fault("input"));
        }
        *bound = n as usize;
    }
    Ok(Action::Query(workspace, xpath, limits))
}
