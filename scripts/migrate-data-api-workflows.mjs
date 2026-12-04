#!/usr/bin/env node
/**
 * Migrate Otto1890 Data Api endpoint workflows in Mongo:
 * replace dataApi nodes with accessFilter → mssqlStoredProc → popiaScrub.
 *
 * Usage:
 *   node scripts/migrate-data-api-workflows.mjs
 *   MONGODB_URI=mongodb://127.0.0.1:27017/botflow DATA_API_SLUG=otto1890-data-api node scripts/migrate-data-api-workflows.mjs
 */
import fs from "fs";
import path from "path";
import crypto from "crypto";
import { fileURLToPath } from "url";
import { MongoClient, ObjectId } from "mongodb";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const URI = process.env.MONGODB_URI || "mongodb://127.0.0.1:27017/botflow";
const SLUG = process.env.DATA_API_SLUG || "otto1890-data-api";
const CREDENTIAL_ID =
  process.env.DATA_API_CREDENTIAL_ID || process.env.OTTO1890_CREDENTIAL_ID || "";
const DELETE_ORPHANS = (process.env.DATA_API_DELETE_ORPHANS || "1") !== "0";

const map = JSON.parse(
  fs.readFileSync(path.join(__dirname, "data-api-endpoint-map.json"), "utf8")
);
const settingsSeed = JSON.parse(
  fs.readFileSync(path.join(__dirname, "data-api-settings-seed.json"), "utf8")
);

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
function endpointKey(method, pathStr) {
  return `${normMethod(method)} ${normPath(pathStr)}`;
}

function nodeParamsFromStep(step) {
  const skip = new Set([
    "type",
    "nodeType",
    "node_type",
    "name",
    "id",
    "parameters",
    "steps",
    "nodes",
  ]);
  const params = {
    ...(step.parameters && typeof step.parameters === "object" ? step.parameters : {}),
  };
  for (const [k, v] of Object.entries(step)) {
    if (skip.has(k)) continue;
    if (params[k] === undefined) params[k] = v;
  }
  return params;
}

function buildSteps(ep, settings) {
  // Pilot allow-list stays on API project dataApi.pilotPrincipals only — never on the node.
  const steps = [
    {
      type: "accessFilter",
      name: "Access Filter",
      mode: "principalBranches",
      principalPaths: settings.principalPaths,
      ...(settings.credentialId ? { credentialId: settings.credentialId } : {}),
    },
    {
      type: "mssqlStoredProc",
      name: "MSSQL Stored Procedure",
      procedure: ep.procedure,
      parameters: ep.parameters || {},
      ...(ep.tableParameters ? { tableParameters: ep.tableParameters } : {}),
      ...(settings.credentialId ? { credentialId: settings.credentialId } : {}),
    },
  ];
  if (!ep.skipPopia) {
    steps.push({
      type: "popiaScrub",
      name: "POPIA Scrub",
      deniedSubstrings: settings.deniedSubstrings,
      allowedKeys: settings.allowedKeys,
    });
  }
  return steps;
}

function buildGraph(existing, ep, steps) {
  const xGap = 280;
  const y = 120;
  const triggerOld = (existing.nodes || []).find((n) => n.type === "apiEndpoint");
  const respondOld = (existing.nodes || []).find((n) => n.type === "apiRespond");
  const triggerId = triggerOld?.id || `n_${shortId()}`;
  const respondId = respondOld?.id || `n_${shortId()}`;

  const triggerParams = {
    ...(triggerOld?.parameters || {}),
    path: ep.path,
    method: normMethod(ep.method),
    auth: ep.auth || triggerOld?.parameters?.auth || "jwt",
    tag: ep.tag || triggerOld?.parameters?.tag || "default",
    summary: ep.summary || triggerOld?.parameters?.summary || ep.name,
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
    edges.push({ id: `e_${shortId()}`, source: prev, target: id });
    prev = id;
  });
  nodes.push({
    id: respondId,
    type: "apiRespond",
    name: "Respond to API",
    position: { x: 80 + xGap * (steps.length + 1), y },
    parameters: {
      statusCode: 200,
      responseData: "firstEntryJson",
      ...(respondOld?.parameters || {}),
    },
  });
  edges.push({ id: `e_${shortId()}`, source: prev, target: respondId });
  return { nodes, edges };
}

function hasDataApi(wf) {
  return (wf.nodes || []).some((n) => n.type === "dataApi");
}

function extractKey(wf) {
  const t = (wf.nodes || []).find((n) => n.type === "apiEndpoint");
  if (!t) return null;
  return endpointKey(t.parameters?.method, t.parameters?.path);
}

async function main() {
  const client = new MongoClient(URI);
  await client.connect();
  const db = client.db();

  const project =
    (await db.collection("api_projects").findOne({ slug: SLUG })) ||
    (await db.collection("apiProjects").findOne({ slug: SLUG }));

  if (!project) {
    console.error(`No API project with slug ${SLUG}`);
    await client.close();
    process.exit(1);
  }

  const projectId = String(project._id);
  console.log("Project", projectId, project.slug);

  const dataApi = { ...settingsSeed, ...(project.dataApi || {}) };
  if (CREDENTIAL_ID) dataApi.credentialId = CREDENTIAL_ID;

  await db.collection("api_projects").updateOne(
    { _id: project._id },
    {
      $set: {
        kind: "dataApi",
        description:
          "Secure clients / holdings / securities via accessFilter → mssqlStoredProc (TVP) → popiaScrub.",
        dataApi,
        updatedAt: new Date().toISOString(),
      },
    }
  );

  const settings = {
    principalPaths: dataApi.principalPaths || settingsSeed.principalPaths,
    pilotPrincipals: dataApi.pilotPrincipals || settingsSeed.pilotPrincipals || [],
    deniedSubstrings: dataApi.deniedSubstrings || settingsSeed.deniedSubstrings,
    allowedKeys: dataApi.allowedKeys || settingsSeed.allowedKeys || [],
    credentialId: dataApi.credentialId || CREDENTIAL_ID || "",
  };

  const workflows = await db
    .collection("workflows")
    .find({
      $or: [{ apiProjectId: projectId }, { api_project_id: projectId }],
    })
    .toArray();

  console.log("Workflows on project:", workflows.length);

  const byKey = new Map();
  for (const wf of workflows) {
    const key = extractKey(wf);
    if (key) byKey.set(key, wf);
  }

  const mappedKeys = new Set();
  let updated = 0;
  let created = 0;

  for (const ep of map) {
    const key = endpointKey(ep.method, ep.path);
    mappedKeys.add(key);
    const steps = buildSteps(ep, settings);
    const existing = byKey.get(key);
    if (existing) {
      const { nodes, edges } = buildGraph(existing, ep, steps);
      await db.collection("workflows").updateOne(
        { _id: existing._id },
        {
          $set: {
            name: ep.name || existing.name,
            nodes,
            edges,
            availableInMcp: ep.availableInMcp !== false,
            updatedAt: new Date().toISOString(),
          },
        }
      );
      // sync api_endpoints index if present
      await db.collection("api_endpoints").updateMany(
        { workflowId: String(existing._id) },
        {
          $set: {
            method: normMethod(ep.method),
            path: ep.path.replace(/^\/+|\/+$/g, ""),
            name: ep.name,
            updatedAt: new Date().toISOString(),
          },
        }
      );
      updated += 1;
      console.log(`  ~ ${ep.method} ${ep.path} (${existing._id})`);
    } else {
      // create minimal workflow doc matching Otto1890 Flow shape
      const id = new ObjectId().toString();
      const { nodes, edges } = buildGraph({}, ep, steps);
      const now = new Date().toISOString();
      const doc = {
        _id: id,
        id,
        name: ep.name,
        kind: "apiEndpoint",
        enabled: true,
        apiProjectId: projectId,
        nodes,
        edges,
        availableInMcp: ep.availableInMcp !== false,
        createdAt: now,
        updatedAt: now,
      };
      await db.collection("workflows").insertOne(doc);
      await db.collection("api_endpoints").updateOne(
        { apiProjectId: projectId, method: normMethod(ep.method), path: normPath(ep.path) },
        {
          $set: {
            apiProjectId: projectId,
            workflowId: id,
            method: normMethod(ep.method),
            path: ep.path.replace(/^\/+|\/+$/g, ""),
            name: ep.name,
            updatedAt: now,
          },
          $setOnInsert: { createdAt: now },
        },
        { upsert: true }
      );
      created += 1;
      console.log(`  + ${ep.method} ${ep.path} (${id})`);
    }
  }

  let deleted = 0;
  for (const wf of workflows) {
    const key = extractKey(wf);
    if (key && mappedKeys.has(key)) continue;
    if (!hasDataApi(wf)) continue;
    if (!DELETE_ORPHANS) {
      console.warn(`  ! orphan with dataApi left: ${wf._id} ${wf.name}`);
      continue;
    }
    await db.collection("workflows").deleteOne({ _id: wf._id });
    await db.collection("api_endpoints").deleteMany({
      $or: [{ workflowId: String(wf._id) }, { workflowId: wf._id }],
    });
    deleted += 1;
    console.log(`  - deleted orphan ${wf._id} (${wf.name})`);
  }

  // Final check
  const left = await db
    .collection("workflows")
    .find({
      $or: [{ apiProjectId: projectId }, { api_project_id: projectId }],
      "nodes.type": "dataApi",
    })
    .toArray();

  console.log(
    `Done: updated=${updated} created=${created} deleted=${deleted} remainingDataApi=${left.length}`
  );
  if (!settings.credentialId) {
    console.log("Tip: set DATA_API_CREDENTIAL_ID before migrate so nodes get a credentialId.");
  }

  await client.close();
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
