use super::*;
use branches::{ProjectRead, ReadReply, Reads};

#[derive(Clone, Debug)]
pub struct Request {
    pub epoch: u64,
    pub project: String,
    pub generation: u64,
}

pub type Reply = ReadReply<Request>;
pub(super) type Calls = Reads<Request>;

impl Request {
    pub(super) fn failed(&self) -> Reply {
        Reply {
            request: self.clone(),
            result: Err(()),
        }
    }
}

impl ProjectRead for Request {
    type Output = Vec<String>;
    type Method = rpc::ProjectsSearchEntries;

    fn target(&self) -> (&str, u64) {
        (&self.project, self.epoch)
    }

    fn payload(&self, root: &str, access: Access) -> Option<Value> {
        access
            .files_read
            .then(|| json!({"cwd":root,"query":"","limit":200,"kind":"file"}))
    }

    fn decode(&self, value: &Value) -> Option<Self::Output> {
        Some(
            value["entries"]
                .as_array()?
                .iter()
                .filter(|entry| entry["kind"] == "file" && entry["ignored"] != true)
                .filter_map(|entry| entry["path"].as_str())
                .filter(|path| {
                    !path.is_empty()
                        && !path.starts_with(['/', '\\'])
                        && path.as_bytes().get(1) != Some(&b':')
                        && !path.contains(['\n', '\r', '\0'])
                        && !path.split(['/', '\\']).any(|part| part == "..")
                })
                .take(200)
                .map(str::to_owned)
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_require_read_scope_and_only_return_relative_file_names() {
        let mut rpc = Session::new();
        let mut shell = Shell::default();
        shell.apply(&json!({"kind":"snapshot","snapshot":{"projects":[{"id":"p","title":"P","workspaceRoot":"/repo"}],"threads":[]}}));
        let mut calls = Calls::default();
        let req = Request {
            epoch: 1,
            project: "p".into(),
            generation: 2,
        };
        let mut access = Access {
            read: true,
            epoch: 1,
            ..Default::default()
        };
        assert!(calls.start(&mut rpc, access, &shell, req.clone()).is_err());
        access.files_read = true;
        let frame = calls.start(&mut rpc, access, &shell, req).ok().unwrap();
        let frame: Value = serde_json::from_str(&frame).unwrap();
        assert_eq!(frame["tag"], "projects.searchEntries");
        assert_eq!(
            frame["payload"],
            json!({"cwd":"/repo","kind":"file","limit":200,"query":""})
        );
        let done = Event::Done {
            request_id: frame["id"].as_str().unwrap().into(),
            value: json!({"entries":[
                {"kind":"file","path":"src/a b.rs"},
                {"kind":"directory","path":"src"},
                {"kind":"file","path":"../other.rs"},
            {"kind":"file","path":"C:/other.rs"},
                {"kind":"file","path":"build.rs","ignored":true}
            ]}),
        };
        let reply = calls.receive(&done, &shell).unwrap();
        assert_eq!(reply.request.generation, 2);
        assert_eq!(reply.result.unwrap(), ["src/a b.rs"]);
    }
}
