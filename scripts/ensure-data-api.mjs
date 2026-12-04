#!/usr/bin/env node
/**
 * Ensure / migrate Data Api API Project endpoint workflows to:
 *   accessFilter → mssqlStoredProc (+ TVP) → popiaScrub
 *
 * Updates existing workflows in place (removes dataApi nodes). Creates missing
 * map endpoints. Deletes leftover project workflows that still only use dataApi
 * and are not in the endpoint map.
 *
 * Usage:
 *   node scripts/ensure-data-api.mjs
 *   BOTFLOW_BASE=http://127.0.0.1:8788 BOTFLOW_TOKEN=... node scripts/ensure-data-api.mjs
 *
 * Optional:
 *   DATA_API_CREDENTIAL_ID=<mssql credential id>
 *   DATA_API_SLUG=<any-slug>   (default: otto1890-data-api)
 *   DATA_API_DATABASE=Otto1890_DataApi
 *   DATA_API_DELETE_ORPHANS=1  (default: 1) delete unmapped workflows that still contain dataApi
 */
import fs from "fs";
import path from "path";
import { fileURLToPath } from "url";
import crypto from "crypto";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const BASE = (process.env.BOTFLOW_BASE || "http://127.0.0.1:8788").replace(/\/$/, "");
const TOKEN = process.env.BOTFLOW_TOKEN || process.env.BOTFLOW_JWT || "";
const CREDENTIAL_ID =
  process.env.DATA_API_CREDENTIAL_ID || process.env.OTTO1890_CREDENTIAL_ID || "";
const SLUG = process.env.DATA_API_SLUG || "otto1890-data-api";
const DATABASE = process.env.DATA_API_DATABASE || "Otto1890_DataApi";
const SERVER = process.env.DATA_API_SERVER || "JNBUT-SQL04\\I01";
const DELETE_ORPHANS = (process.env.DATA_API_DELETE_ORPHANS || "1") !== "0";

const headers = {
  "Content-Type": "application/json",
  ...(TOKEN ? { Authorization: `Bearer ${TOKEN}` } : {}),
};

const LEGACY_OP_TO_PROC = {
  list_my_branches: "ai.ListBranchesForEmail",
  listMyBranches: "ai.ListBranchesForEmail",
  branches: "ai.ListBranchesForEmail",
  search_clients: "ai.SearchClients",
  searchClients: "ai.SearchClients",
  get_client: "ai.GetClient",
  getClient: "ai.GetClient",
  count_clients: "ai.CountClients",
  countClients: "ai.CountClients",
  get_portfolio_summary: "ai.GetPortfolioSummary",
  getPortfolioSummary: "ai.GetPortfolioSummary",
  portfolio: "ai.GetPortfolioSummary",
  get_client_holdings: "ai.GetClientHoldings",
  getClientHoldings: "ai.GetClientHoldings",
  holdings: "ai.GetClientHoldings",
  list_stale_valuations: "ai.ListStaleValuations",
  listStaleValuations: "ai.ListStaleValuations",
  stale_valuations: "ai.ListStaleValuations",
  search_securities: "ai.SearchSecurities",
  searchSecurities: "ai.SearchSecurities",
  get_security: "ai.GetSecurity",
  getSecurity: "ai.GetSecurity",
  find_clients_by_security: "ai.FindClientsBySecurity",
  findClientsBySecurity: "ai.FindClientsBySecurity",
  security_holders: "ai.FindClientsBySecurity",
};

function shortId() {
  return crypto.randomBytes(4).toString("hex");
}

function normPath(p) {
  return String(p || "")
    .trim()
    .replace(/^\/+|\/+$/g, "")
    .toLowerCase();
}

function normMethod(m) {
  return String(m || "GET").trim().toUpperCase();
}

async function api(method, urlPath, body) {
  const res = await fetch(`${BASE}${urlPath}`, {
    method,
    headers,
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const text = await res.text();
  let json;
  try {
    json = text ? JSON.parse(text) : null;
  } catch {
    json = { raw: text };
  }
  if (!res.ok) {
    throw new Error(`${method} ${urlPath} → ${res.status}: ${text.slice(0, 500)}`);
  }
  return json;
}

function buildSteps(ep, settings) {
  const {
    principalPaths,
    deniedSubstrings,
    allowedKeys,
    credentialId,
  } = settings;
  // Pilot allow-list stays on API project dataApi.pilotPrincipals only — never on the node.
  const steps = [
    {
      type: "accessFilter",
      name: "Access Filter",
      mode: "principalBranches",
      principalPaths,
      ...(credentialId ? { credentialId } : {}),
    },
    {
      type: "mssqlStoredProc",
      name: "MSSQL Stored Procedure",
      procedure: ep.procedure,
      parameters: ep.parameters || {},
      ...(ep.tableParameters ? { tableParameters: ep.tableParameters } : {}),
      ...(credentialId ? { credentialId } : {}),
    },
  ];
  if (!ep.skipPopia) {
    steps.push({
      type: "popiaScrub",
      name: "POPIA Scrub",
      deniedSubstrings,
      allowedKeys,
    });
  }
  return steps;
}

function nodeParamsFromStep(step) {
  // Keep scalar proc args nested under `parameters` — mssqlStoredProc reads
  // node.parameters.parameters (not flattened Email/Query/… on the root).
  const skip = new Set([
    "type",
    "nodeType",
    "node_type",
    "name",
    "id",
    "steps",
    "nodes",
  ]);
  const params = {};
  for (const [k, v] of Object.entries(step)) {
    if (skip.has(k)) continue;
    params[k] = v;
  }
  if (
    step.parameters &&
    typeof step.parameters === "object" &&
    !Array.isArray(step.parameters)
  ) {
    params.parameters = step.parameters;
  }
  return params;
}

/** Rebuild apiEndpoint → steps → apiRespond graph for an existing or new workflow. */
function buildWorkflowGraph(existing, ep, steps) {
  const xGap = 280;
  const y = 120;
  const triggerId =
    existing?.nodes?.find((n) => n.type === "apiEndpoint" || n.node_type === "apiEndpoint")?.id ||
    `n_${shortId()}`;
  const respondId =
    existing?.nodes?.find((n) => n.type === "apiRespond" || n.node_type === "apiRespond")?.id ||
    `n_${shortId()}`;

  const oldTrigger = existing?.nodes?.find(
    (n) => (n.type || n.node_type) === "apiEndpoint"
  );
  const oldRespond = existing?.nodes?.find(
    (n) => (n.type || n.node_type) === "apiRespond"
  );

  const triggerParams = {
    ...(oldTrigger?.parameters || {}),
    path: ep.path,
    method: normMethod(ep.method),
    auth: ep.auth || oldTrigger?.parameters?.auth || "jwt",
    tag: ep.tag || oldTrigger?.parameters?.tag || "default",
    summary: ep.summary || oldTrigger?.parameters?.summary || ep.name,
  };
  if (ep.requestQuerySchema) triggerParams.requestQuerySchema = ep.requestQuerySchema;
  if (ep.requestBodySchema) triggerParams.requestBodySchema = ep.requestBodySchema;

  const nodes = [
    {
      id: triggerId,
      type: "apiEndpoint",
      name: "API Endpoint",
      position: { x: 80, y },
      parameters: triggerParams,
    },
  ];
  const edges = [];
  let prev = triggerId;

  steps.forEach((step, i) => {
    const id = `n_${shortId()}`;
    nodes.push({
      id,
      type: step.type,
      name: step.name || step.type,
      position: { x: 80 + xGap * (i + 1), y },
      parameters: nodeParamsFromStep(step),
    });
    edges.push({
      id: `e_${shortId()}`,
      source: prev,
      target: id,
    });
    prev = id;
  });

  const respondParams = {
    statusCode: 200,
    responseData: "firstEntryJson",
    ...(oldRespond?.parameters || {}),
    ...(ep.respond || {}),
  };
  nodes.push({
    id: respondId,
    type: "apiRespond",
    name: "Respond to API",
    position: { x: 80 + xGap * (steps.length + 1), y },
    parameters: respondParams,
  });
  edges.push({ id: `e_${shortId()}`, source: prev, target: respondId });

  return { nodes, edges };
}

function workflowHasDataApi(wf) {
  return (wf.nodes || []).some((n) => (n.type || n.node_type) === "dataApi");
}

function endpointKey(method, path) {
  return `${normMethod(method)} ${normPath(path)}`;
}

function extractEndpointKeyFromWorkflow(wf) {
  const trigger = (wf.nodes || []).find(
    (n) => (n.type || n.node_type) === "apiEndpoint"
  );
  if (!trigger) return null;
  const p = trigger.parameters || {};
  return endpointKey(p.method, p.path);
}

async function main() {
  const map = JSON.parse(
    fs.readFileSync(path.join(__dirname, "data-api-endpoint-map.json"), "utf8")
  );
  const settingsSeed = JSON.parse(
    fs.readFileSync(path.join(__dirname, "data-api-settings-seed.json"), "utf8")
  );

  const listed = await api("GET", "/api/api-projects");
  const projects = listed.projects || [];
  let project = projects.find((p) => p.slug === SLUG);

  const projectMeta = {
    ...settingsSeed,
    database: DATABASE,
    server: SERVER,
    mock: false,
    credentialId: CREDENTIAL_ID || undefined,
  };

  if (!project) {
    const created = await api("POST", "/api/api-projects", {
      name: "Otto1890 Data Api",
      slug: SLUG,
      version: "v1",
      description:
        "Secure clients / holdings / securities via accessFilter → mssqlStoredProc (TVP) → popiaScrub.",
      kind: "dataApi",
      enabled: true,
      dataApi: projectMeta,
    });
    project = created.project || created;
    console.log("Created API project", project._id || project.id, project.slug);
  } else {
    const id = project._id || project.id;
    const patch = {
      kind: "dataApi",
      description:
        "Secure clients / holdings / securities via accessFilter → mssqlStoredProc (TVP) → popiaScrub.",
      dataApi: {
        ...settingsSeed,
        ...(project.dataApi || {}),
        database: DATABASE,
        server: (project.dataApi && project.dataApi.server) || SERVER,
        ...(CREDENTIAL_ID ? { credentialId: CREDENTIAL_ID } : {}),
        domains: (project.dataApi && project.dataApi.domains) || settingsSeed.domains,
        deniedSubstrings:
          (project.dataApi && project.dataApi.deniedSubstrings) ||
          settingsSeed.deniedSubstrings,
        allowedKeys:
          (project.dataApi && project.dataApi.allowedKeys) || settingsSeed.allowedKeys,
        principalPaths:
          (project.dataApi && project.dataApi.principalPaths) ||
          settingsSeed.principalPaths,
        pilotPrincipals:
          (project.dataApi && project.dataApi.pilotPrincipals) ||
          settingsSeed.pilotPrincipals,
      },
    };
    const updated = await api("PUT", `/api/api-projects/${id}`, patch);
    project = updated.project || updated;
    console.log("Updated API project", id, project.slug);
  }

  const projectId = project._id || project.id;
  const detail = await api("GET", `/api/api-projects/${projectId}`);
  const existingWorkflows = detail.workflows || [];

  // Load full workflow docs for matching
  const fullWorkflows = [];
  for (const w of existingWorkflows) {
    const wid = w._id || w.id;
    if (!wid) continue;
    try {
      const wf = await api("GET", `/api/workflows/${wid}`);
      fullWorkflows.push(wf.workflow || wf);
    } catch (err) {
      console.warn(`  ! load workflow ${wid}:`, String(err.message || err));
    }
  }

  const byKey = new Map();
  for (const wf of fullWorkflows) {
    const key = extractEndpointKeyFromWorkflow(wf);
    if (key) byKey.set(key, wf);
  }

  const settings = {
    principalPaths:
      (project.dataApi && project.dataApi.principalPaths) || settingsSeed.principalPaths,
    pilotPrincipals:
      (project.dataApi && project.dataApi.pilotPrincipals) ||
      settingsSeed.pilotPrincipals ||
      [],
    deniedSubstrings:
      (project.dataApi && project.dataApi.deniedSubstrings) ||
      settingsSeed.deniedSubstrings,
    allowedKeys:
      (project.dataApi && project.dataApi.allowedKeys) || settingsSeed.allowedKeys || [],
    credentialId: CREDENTIAL_ID || (project.dataApi && project.dataApi.credentialId) || "",
  };

  let updatedCount = 0;
  let createdCount = 0;
  const mappedKeys = new Set();

  for (const ep of map) {
    const key = endpointKey(ep.method, ep.path);
    mappedKeys.add(key);
    const steps = buildSteps(ep, settings);
    const existing = byKey.get(key);

    if (existing) {
      const wid = existing._id || existing.id;
      const { nodes, edges } = buildWorkflowGraph(existing, ep, steps);
      const patch = {
        ...existing,
        name: ep.name || existing.name,
        nodes,
        edges,
        // drop any stale dataApi references from settings if present
      };
      if (ep.availableInMcp !== false) {
        patch.availableInMcp = true;
        patch.available_in_mcp = true;
      }
      await api("PUT", `/api/workflows/${wid}`, patch);
      updatedCount += 1;
      const types = nodes
        .filter((n) => n.type !== "apiEndpoint" && n.type !== "apiRespond")
        .map((n) => n.type)
        .join(" → ");
      console.log(`  ~ ${ep.method} ${ep.path} → ${wid} (${types})`);
    } else {
      try {
        const created = await api("POST", `/api/api-projects/${projectId}/endpoints`, {
          name: ep.name,
          method: ep.method,
          path: ep.path,
          auth: ep.auth || "jwt",
          tag: ep.tag,
          summary: ep.summary,
          requestQuerySchema: ep.requestQuerySchema,
          requestBodySchema: ep.requestBodySchema,
          availableInMcp: ep.availableInMcp !== false,
          steps,
          respond: { statusCode: 200, responseData: "firstEntryJson" },
        });
        createdCount += 1;
        const wid = created.workflow?.id || created.id || created._id;
        console.log(`  + ${ep.method} ${ep.path} → ${wid || "ok"}`);
      } catch (err) {
        console.warn(`  ! create ${ep.method} ${ep.path}:`, String(err.message || err));
      }
    }
  }

  // Orphans: still have dataApi and not in map (or map path mismatch) → migrate via legacy op or delete
  let deletedCount = 0;
  let migratedOrphans = 0;
  for (const wf of fullWorkflows) {
    const key = extractEndpointKeyFromWorkflow(wf);
    if (key && mappedKeys.has(key)) continue;
    if (!workflowHasDataApi(wf)) continue;

    const dataApiNode = (wf.nodes || []).find(
      (n) => (n.type || n.node_type) === "dataApi"
    );
    const op = dataApiNode?.parameters?.operation;
    const procedure = LEGACY_OP_TO_PROC[op];
    const trigger = (wf.nodes || []).find(
      (n) => (n.type || n.node_type) === "apiEndpoint"
    );
    const tp = trigger?.parameters || {};

    if (procedure) {
      const ep = {
        name: wf.name,
        method: tp.method || "GET",
        path: tp.path || "unknown",
        auth: tp.auth || "jwt",
        tag: tp.tag,
        summary: tp.summary || wf.name,
        procedure,
        parameters: {},
        tableParameters: procedure.includes("ListBranches")
          ? undefined
          : {
              Branches: {
                typeName: "ai.BranchList",
                columns: ["BranchCode"],
                rows: "={{ $json.branches }}",
              },
            },
        requestQuerySchema: tp.requestQuerySchema,
        requestBodySchema: tp.requestBodySchema,
      };
      if (procedure === "ai.ListBranchesForEmail") {
        ep.parameters = { Email: "={{ $json.email || $json.principal }}" };
        delete ep.tableParameters;
      }
      const steps = buildSteps(ep, settings);
      const wid = wf._id || wf.id;
      const { nodes, edges } = buildWorkflowGraph(wf, ep, steps);
      await api("PUT", `/api/workflows/${wid}`, { ...wf, nodes, edges });
      migratedOrphans += 1;
      console.log(`  ~ orphan ${ep.method} ${ep.path} (${op} → ${procedure}) → ${wid}`);
    } else if (DELETE_ORPHANS) {
      const wid = wf._id || wf.id;
      try {
        await api("DELETE", `/api/workflows/${wid}`);
        deletedCount += 1;
        console.log(`  - deleted orphan workflow ${wid} (had dataApi, no map/proc)`);
      } catch (err) {
        console.warn(`  ! delete ${wid}:`, String(err.message || err));
      }
    } else {
      console.warn(
        `  ! left orphan workflow ${wf._id || wf.id} with dataApi (set DATA_API_DELETE_ORPHANS=1 to remove)`
      );
    }
  }

  // Final sweep: any remaining dataApi nodes on mapped workflows (shouldn't happen)
  const detail2 = await api("GET", `/api/api-projects/${projectId}`);
  let remainingDataApi = 0;
  for (const w of detail2.workflows || []) {
    const wid = w._id || w.id;
    try {
      const wf = await api("GET", `/api/workflows/${wid}`);
      const doc = wf.workflow || wf;
      if (workflowHasDataApi(doc)) {
        remainingDataApi += 1;
        console.warn(`  ! still has dataApi: ${wid} (${doc.name})`);
      }
    } catch {
      /* ignore */
    }
  }

  console.log(
    `Done ${SLUG}: updated=${updatedCount} created=${createdCount} orphanMigrated=${migratedOrphans} deleted=${deletedCount} remainingDataApi=${remainingDataApi}`
  );
  console.log(`Swagger: ${BASE}/apis/${SLUG}/swagger`);
  if (!settings.credentialId) {
    console.log(
      "Set DATA_API_CREDENTIAL_ID and re-run so accessFilter / mssqlStoredProc get a credential."
    );
  }
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
