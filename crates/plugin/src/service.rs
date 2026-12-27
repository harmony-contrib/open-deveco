//! One bounded request/response between two active components. Neither
//! guest chooses the source identity, approval state, nor storage namespace.
use crate::{
    PluginHost,
    api::{
        DependencyState, Extension, Request,
        storage::{Call, Reply, validate as validate_storage},
    },
    package::valid_id,
    registry::Registry,
    storage::Ticket,
};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ServiceCall {
    plugin: String,
    id: String,
    input: Value,
}

pub(super) fn validate(ext: &Extension) -> Result<(), String> {
    let clients = ext
        .config
        .get("clients")
        .and_then(Value::as_array)
        .ok_or("plugin.service requires clients")?;
    if !ext.executable
        || clients.is_empty()
        || clients.len() > 256
        || clients.iter().any(|c| !c.as_str().is_some_and(valid_id))
    {
        return Err("plugin.service requires an executable and explicit client IDs".into());
    }
    Ok(())
}

fn is_service(reply: &Reply) -> bool {
    reply
        .response
        .data
        .get("service")
        .is_some_and(|value| value.get("plugin").is_some() && value.get("id").is_some())
}

fn only_data(reply: &Reply) -> Result<(), String> {
    if reply.response.message.is_some() || reply.response.replace_selection.is_some() {
        return Err("Service messages may only transfer data".into());
    }
    Ok(())
}

impl PluginHost {
    fn execute(
        &self,
        snapshot: &Registry,
        id: &str,
        call: &Call,
        host_text: Option<&str>,
        background: bool,
    ) -> Result<Reply, String> {
        self.execute_inner(snapshot, id, call, host_text, background)
            .inspect_err(|e| {
                if let Some(entry) = snapshot.entries.get(id) {
                    entry.failure(e);
                }
            })
    }
    fn execute_inner(
        &self,
        snapshot: &Registry,
        id: &str,
        call: &Call,
        host_text: Option<&str>,
        background: bool,
    ) -> Result<Reply, String> {
        let compiled = self.compiled(snapshot, id)?;
        let check = || {
            if self.snapshot().catalog.generation == snapshot.catalog.generation {
                Ok(())
            } else {
                Err("Plugin registry changed during invocation")
            }
        };
        check()?;
        let serialized = serde_json::to_string(call).map_err(|e| e.to_string())?;
        let host = self.host_context(snapshot, id, &call.request, host_text, background)?;
        let result = compiled.invoke_with_host_mode(
            &serialized,
            host,
            |error| snapshot.entries[id].runtime_failure(error),
            background,
        )?;
        check()?;
        serde_json::from_str(&result).map_err(|e| format!("Invalid plugin response: {e}"))
    }

    pub(super) fn invoke_component(
        &self,
        snapshot: &Registry,
        id: &str,
        mut call: Call,
        host_text: Option<&str>,
        background: bool,
    ) -> Result<Reply, String> {
        let first = self.execute(snapshot, id, &call, host_text, background)?;
        if !is_service(&first) {
            return Ok(first);
        }
        if call.request.kind == "extension" && call.request.data["point"] == "plugin.events" {
            return Err("Event handlers cannot chain plugin services".into());
        }
        only_data(&first)?;
        if first
            .response
            .data
            .as_object()
            .is_none_or(|obj| obj.len() != 1)
        {
            return Err("Service call must be the only response field".into());
        }
        let service: ServiceCall = serde_json::from_value(first.response.data["service"].clone())
            .map_err(|e| format!("Invalid service request: {e}"))?;
        if let Some(values) = &first.storage {
            if call.storage.is_none() {
                return Err("Missing storage.private permission".into());
            }
            validate_storage(values)?;
            call.storage = Some(values.clone());
        }
        let result = self.request_service(snapshot, id, &service)?;
        call.request.kind = "serviceResult".to_owned();
        call.request.data = json!({"plugin":service.plugin, "id":service.id, "result":result});
        let mut final_reply = self.execute(snapshot, id, &call, host_text, background)?;
        if is_service(&final_reply) {
            return Err("Only one service call per invocation is permitted".into());
        }
        final_reply.storage = final_reply.storage.or(first.storage);
        Ok(final_reply)
    }

    fn request_service(
        &self,
        snapshot: &Registry,
        caller: &str,
        service: &ServiceCall,
    ) -> Result<Value, String> {
        let catalog = &snapshot.catalog;
        let id = &service.plugin;
        if !catalog.has_permission(caller, &format!("service.call.{id}"))
            || !catalog.plugins.iter().any(|p| {
                p.id == caller
                    && p.dependencies
                        .iter()
                        .any(|dep| dep.id == *id && dep.state == DependencyState::Active)
            })
        {
            return Err(format!(
                "{caller} lacks an authorized, active dependency on {id}"
            ));
        }
        let target = catalog
            .plugins
            .iter()
            .find(|plugin| plugin.id == *id && plugin.enabled)
            .ok_or("Inactive service provider")?;
        let ext = catalog
            .contributions("plugin.service", 1)
            .find(|ext| ext.plugin_id == *id && ext.id == service.id && ext.executable)
            .ok_or("Unknown plugin service")?;
        if !ext.config["clients"]
            .as_array()
            .is_some_and(|clients| clients.iter().any(|client| client == caller))
        {
            return Err(format!(
                "{} does not accept calls from {caller}",
                service.id
            ));
        }
        let storage = if catalog.has_permission(id, "storage.private") {
            Some(Ticket::begin(&self.dir, id, &snapshot.index.records[id])?.1)
        } else {
            None
        };
        let call = Call {
            request: Request {
                generation: catalog.generation,
                kind: "service".into(),
                command: service.id.clone(),
                settings: target.values.clone(),
                data: service.input.clone(),
                ..Default::default()
            },
            storage,
        };
        let reply = self.execute(snapshot, id, &call, None, false)?;
        only_data(&reply)?;
        if is_service(&reply) || reply.storage.is_some() {
            return Err("Services cannot nest calls or mutate storage".into());
        }
        Ok(reply.response.data)
    }
}
