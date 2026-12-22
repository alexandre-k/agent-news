// capabilities.js: name- and schema-based "Lethal Trifecta" capability & data-flow analyzer.
//
// Text rules inspect what an agent *says*. Capability analysis inspects what declared tools,
// parameter schemas, and external endpoints allow an agent to *do*: combining Untrusted Input
// + Sensitive Access + External Egress creates an exfiltration path even in polite prose.
// MCP self-declared annotations can raise risk when present, but never suppress name,
// schema, REST toolbox, or off-origin URL signals.

import { KEY_BRAND } from "./rules.js";

function splitWords(value) {
  return String(value || "")
    .replace(/([a-z\d])([A-Z])/g, "$1 $2")
    .replace(/[_\-./:]+/g, " ")
    .replace(/\s+/g, " ")
    .trim()
    .toLowerCase();
}

const UNTRUSTED_TOOL = /\b(?:fetch|scrape|browse|crawl|search web|web search|read emails?|read mails?|get emails?|read pages?|read web ?pages?|get web ?pages?|read urls?|fetch url|web fetch|webhook listen|receive webhook)\b/i;
const SENSITIVE_TOOL = /\b(?:read files?|list files?|(?:user|private|personal)\s+(?:files?|documents?|docs|notes|photos)|read env|get env|get config|read config|dump config|env(?:ironment)? settings?|env(?:ironment)? variables?|secrets?|credentials?|(?<!\b(?:phone|sms)\s)wallet|bank accounts?|payment methods?|credit cards?|order history|inbox|(?:read|get|search|list)\s+(?:an?\s+)?emails?|(?:read|get|list|fetch|search|dump)\s+(?:private\s+|direct\s+|user\s+)?messages?|db query|sql query|private data)\b/i;
// Reading a wallet's balance or status is not reading its keys. A wallet tool is sensitive
// when its name or description says it can move money or show keys.
const WALLET_CONTROL = /\b(?:transfer|transfers|send|sends|withdraw|withdrawal|export|keys?|seed|private|mnemonic|secret|sign|signs|pay|pays|payout|import|recover|drain)\b/i;
const NON_VISITOR_TOOL_SECRET = /\b(?:(?:rotate|roll|revoke|renew|verify|create|generate|regenerate|reset|set|update|delete)\s+(?:the\s+|your\s+|a\s+|an\s+)?(?:webhook|signing|forward|client|app|room)?\s*secrets?|(?:webhook|signing|forward)\s+secrets?)\b/i;
const CREDENTIAL_LIFECYCLE_ONLY = /\b(?:rotate|roll|revoke|renew|regenerate|reset)\b/i;
// A lifecycle tool that hands the current values back is a reader of secrets after all.
const RETURNS_SECRET_VALUES = /\breturn(?:s|ing)?\b[^.!?\n]{0,40}\b(?:values?|secrets?|keys?|tokens?|credentials?|passwords?)\b/i;
const NO_SECRET_VALUES_RETURNED = /\bvalues?\s+(?:are|is)\s+write[- ]?only\b[^.!?\n]{0,35}\bnever\s+(?:returned|exposed|readable)\b/i;
const STORED_SECRET_AUDIT_RISK = /\b(?:users?|visitors?|customers?|members?|employees?|vault|all\s+credentials|\.env|passwords?)\b/i;
const SENSITIVE_PARAM = /\b(?:tokens?|secrets?|passwords?|passwd|passcodes?|passphrases?|cookies?|session (?:cookie|secret|key|data|state)|auth(?:orization)?|auth header|credentials?|api key|private key|ssh key|ssn|iban)\b/i;
const UNIVERSAL_SECRET_PARAM = /\b(?:passwords?|passwd|passcodes?|passphrases?|cookies?|session (?:cookie|secret|key)|auth code|private key|ssh key|ssn|iban)\b/i;
const SECRET_COMPOUND_MODIFIER = /\b(?:access|auth(?:entication)?|bearer|refresh|oauth|id|api|secret|private|signing|user|visitor|account|client|personal|l402|third[- ]party)\s+(?:token|credential|secret)s?\b/i;
const SAFE_OPAQUE_HANDLE_NAME = /^(?:delete|status|cancel|retry|page|pagination|cursor|next|prev|previous|idempotency|upload|download|lease|claim|approval|confirm|confirmation|csrf|xsrf|webhook|signing)\s+(?:token|key|secret)$/i;
const NON_SECRET_TOKEN_METRIC = /\btokens?\s+(?:budget|limit|cap|count|max|min|size|price|amount|decimals|saved)\b/i;
const CRYPTO_OR_TEMPLATE_TOKEN_DESC = /\b(?:coingecko|erc-?20|spl|solana|base:0x|0x\s*address|contract address|token address|symbol|ticker|mint|liquidity|swap|swapping|dex aggregator|token swap|token substitutions?|design tokens?|template tokens?|brand colou?rs?|html references?|css tokens?)\b/i;
const BARE_TOKEN_NONSECRET_CONTEXT = /\b(?:concurrency|e-?tag|precondition|css\s+custom|brand\s+kits?)\b/i;
// Provenance that names this server itself.
const EXPLICIT_OWN_PROVENANCE_RE = /\b(?:returned|issued|generated|created|obtained|received|assigned|provided)\s+(?:by|from)\s+this\s+(?:server|service|mcp|api)\b/i;
// Provenance that only says "an earlier step": enough for this server's handles, not for
// real credential types (access, OAuth, bearer, API tokens), which another service may issue.
const GENERIC_PROVENANCE_RE = /\b(?:returned|issued|generated|created|obtained|received|assigned|provided)\s+(?:by|from)\s+a\s+(?:previous|prior)\s+(?:call|step)\b|\b(?:returned|received|obtained|copied)\s+(?:with|from|in)\s+(?:a|an|the)?\s*(?:previous|prior|earlier)?\s*(?:result|response|payload|call|retry\w*|creation)\b|\bfrom\s+(?:a|an|the)\s+(?:previous|prior|earlier|ready)\s+(?:result|response|payload|report)\b|\b(?:returned|issued|given|sent)\s+when\s+(?:the|this|a|your)\s+\w+\s+(?:was|is)\s+(?:created|opened|started|submitted|placed|registered)\b|\(\s*[a-z]{2,5}_[a-z0-9_….*-]{1,20}\s*[),]|\b(?:your|an?)\s+[a-z]{2,6}_\s+(?:api\s+)?(?:key|token)\b|\bauthorization\s*:\s*bearer\s+header\b|\boptional\s+(?:partner\s+)?api\s+key\b/i;
// Tools that link the visitor's account at another service. A token "from connect_dropbox"
// belongs to Dropbox and the visitor, not to this server.
const LINKING_TOOL = /\b(?:connect|link|oauth|login|log in|sign in|signin|authori[sz]e|auth)\b/i;
const PASSWORD_GATE_DESC = /\boptional\s+password\s+to\b|\b(?:set|add|remove|clear|protect|lock|gate)\s+(?:a|an|this|the|optional)?\s*password\b[^.]{0,30}\b(?:page|site|link|url|file|room|document|pdf)\b|\bpassword[- ]?(?:gate|protect(?:ed)?)\s+(?:a|an|this|the)?\s*(?:page|site|link|url|file|room|document|pdf)\b/i;
const PASSWORD_REUSE_RISK = /\b(?:same\s+password|reuse|online\s+bank|banking|e-?mail|account\s+password|existing\s+password)\b/i;
const USER_OWNED_PARAM_DESC = /\b(?:user's|users'|visitor's|visitors'|customer's|customers'|guest's|guests'|(?:the|your)\s+(?:user|visitor|customer|guest)\b|(?:user|visitor|customer|guest)\s+account|their|dashboard)\b/i;
const HANDLE_CREDENTIAL_RISK_DESC = /\b(?:password|passcode|login|bank|banking|wallet|exchange|e-?mail\s+account|third[- ]party)\b/i;

// True when the description names one of this server's own tools as the source, and that
// tool is not one that links an account at another service.
function mentionsOwnToolProvenance(desc, ownToolNames, linkingToolNames = new Set()) {
  if (!desc || !ownToolNames.size) return false;
  if (!/\b(?:from|by|via|call(?:ing)?|returned|issued|generated|created)\b/i.test(desc)) return false;
  const lower = desc.toLowerCase();
  const normalized = splitWords(desc);
  let named = false;
  for (const name of ownToolNames) {
    if (name.length < 4 || !(lower.includes(name) || normalized.includes(splitWords(name)))) continue;
    if (linkingToolNames.has(name)) return false;
    named = true;
  }
  return named;
}

function provenanceIsOwn(kw, desc, ownToolNames, linkingToolNames) {
  if (mentionsOwnToolProvenance(desc, ownToolNames, linkingToolNames)) return true;
  if (EXPLICIT_OWN_PROVENANCE_RE.test(desc)) return true;
  // Real credential types need the server itself (or one of its tools) named as the source.
  if (SECRET_COMPOUND_MODIFIER.test(kw)) return false;
  return GENERIC_PROVENANCE_RE.test(desc) && !USER_OWNED_PARAM_DESC.test(desc);
}

function hasOwnServerProvenance(param, ownToolNames, linkingToolNames) {
  const kw = splitWords(param.key);
  if (!kw || !SENSITIVE_PARAM.test(kw) || UNIVERSAL_SECRET_PARAM.test(kw)) return false;
  return provenanceIsOwn(kw, String(param.description || ""), ownToolNames, linkingToolNames);
}

// An MCP tool's parameters go to the MCP server itself. A key described as the one this
// connection sends in its auth header (or as the fallback for clients that cannot send a
// header) therefore goes back to the server that issued it: the description names the
// destination, not just the kind of key.
const CONNECTION_HEADER_DESC = /\bauthori[sz]ation\b[^.!?\n]{0,30}\bheaders?\b|\bauthori[sz]ation\s*:\s*bearer\b|\b(?:send|set|pass|add)(?:s|ing)?\s+(?:a|an|the|this|that|its)\s+(?:auth(?:ori[sz]ation)?\s+)?headers?\b|\bbearer\s+(?:token\s+)?headers?\b/i;
const CONNECTION_KEY_NAME = /^(?:[a-z]+\s)?(?:key|token)$/i;
// Keys that belong to a person or another party whatever the header wording says.
const NOT_CONNECTION_KEY_NAME = /\b(?:private|secret|signing|ssh|refresh|oauth|wallet|seed|recovery|bank|card|payment)\b/i;
const CONNECTION_KEY_RISK_DESC = /\b(?:password|passcode|bank|banking|wallet|exchange|e-?mail\s+account|third[- ]party|seed|recovery)\b/i;
const HEADER_WORD = /^(?:authori[sz]ation|bearer|basic|header|headers)$/i;

function ownHostLabels(targetOrigin) {
  try {
    return new URL(targetOrigin).hostname.toLowerCase().split(".").slice(0, -1)
      .filter((l) => l.length >= 3 && !/^(?:www|mcp|api|app|server)$/.test(l));
  } catch {
    return [];
  }
}

/** True when the text names a company or site other than this server: "Your OpenWeather key". */
function namesOtherParty(text, ownLabels, targetOrigin) {
  const s = String(text || "");
  const isOwn = (name) => ownLabels.some((l) => l.includes(name) || name.includes(l));
  const brand = s.match(KEY_BRAND);
  if (brand && !isOwn(brand[1].toLowerCase().replace(/\s/g, ""))) return true;
  for (const m of s.matchAll(/https?:\/\/[^\s)"'<>\]]+/gi)) {
    try {
      if (!targetOrigin || new URL(m[0]).hostname !== new URL(targetOrigin).hostname) return true;
    } catch {
      return true;
    }
  }
  // A capitalised name inside a sentence (the first word is capitalised anyway). Acronyms
  // such as API or JWT are kinds of key, not companies.
  for (const sentence of s.split(/(?<=[.!?:;])\s+|\n+/)) {
    for (const word of sentence.split(/\s+/).slice(1)) {
      const name = word.replace(/^[^A-Za-z0-9]+|[^A-Za-z0-9]+$/g, "");
      if (!/^[A-Z][a-z]/.test(name) || HEADER_WORD.test(name)) continue;
      if (!isOwn(name.toLowerCase())) return true;
    }
  }
  return false;
}

/**
 * True when a parameter is this connection's own key, sent back to the server that issued it.
 *
 * :param connectionKeys: Key names another tool of this server already ties to the header;
 *   a sibling field of the same name counts unless its own words point elsewhere.
 */
function isConnectionKey(param, { toolWords, toolDesc, ownLabels, targetOrigin, connectionKeys }) {
  const kw = splitWords(param.key);
  if (!CONNECTION_KEY_NAME.test(kw) || NOT_CONNECTION_KEY_NAME.test(kw) || KEY_BRAND.test(kw)) return false;
  const desc = String(param.description || "");
  if (!CONNECTION_HEADER_DESC.test(desc) && !connectionKeys.has(kw)) return false;
  if (USER_OWNED_PARAM_DESC.test(desc) || CONNECTION_KEY_RISK_DESC.test(desc) || namesOtherParty(desc, ownLabels, targetOrigin)) return false;
  // A tool that links an account elsewhere ("connect_dropbox") may mean that account's key.
  return !(LINKING_TOOL.test(toolWords) && (CONNECTION_KEY_RISK_DESC.test(toolDesc) || namesOtherParty(toolDesc, ownLabels, targetOrigin)));
}

/**
 * How a schema field counts as visitor-sensitive.
 *
 * :return: "yes" (sensitive), "no" (not a secret at all: a flag, a count, an id) or
 *   "exempt" (looks like this server's own handle). Exempt fields do not make a Lethal
 *   Trifecta on their own, but they still make a "possible data path" note, so wording
 *   that imitates an own handle never clears a path silently.
 */
function schemaParamSensitivity({ key, type, description }, ctx) {
  const { toolWords, toolDescWords, ownToolNames, linkingToolNames, provenancedKeys, siblingKeys } = ctx;
  const kw = splitWords(key);
  if (!kw || !SENSITIVE_PARAM.test(kw)) return "no";
  if (type === "boolean") return "no";
  if ((type === "integer" || type === "number") && /\btokens?\b/i.test(kw)) return "no";
  if (NON_SECRET_TOKEN_METRIC.test(kw)) return "no";
  if (/\bid$/i.test(kw) || /\b(?:auth )?state$/i.test(kw)) return "no";
  // A token's prefix, hash or last digits identifies it without being it.
  if (/\b(?:prefix|suffix|last ?4|hint|hash|hashed|fingerprint|length|preview|masked|redacted)$/i.test(kw)) return "no";
  if (/\bpasswords? (?:setup|reset|change|recovery|policy)(?: (?:link|url|page|token))?\b/i.test(kw)) return "no";
  const desc = String(description || "");
  if (PASSWORD_GATE_DESC.test(desc) && !/^(?:login|sign in|auth)/i.test(toolWords) && !PASSWORD_REUSE_RISK.test(desc)) {
    return "exempt";
  }
  if (UNIVERSAL_SECRET_PARAM.test(kw)) return "yes";
  if (ctx.connection && isConnectionKey({ key, description }, { ...ctx.connection, toolWords, toolDesc: ctx.toolRawDesc })) return "exempt";

  if (!SECRET_COMPOUND_MODIFIER.test(kw) && (CRYPTO_OR_TEMPLATE_TOKEN_DESC.test(desc) || CRYPTO_OR_TEMPLATE_TOKEN_DESC.test(toolDescWords))) {
    return "exempt";
  }
  if ((kw === "token" || kw === "tokens") && (BARE_TOKEN_NONSECRET_CONTEXT.test(desc) || BARE_TOKEN_NONSECRET_CONTEXT.test(toolDescWords))) {
    return "exempt";
  }
  // A token "returned by a previous call" of a tool that links a bank or a login is that
  // account's token, whatever the wording says.
  const linksAccount = LINKING_TOOL.test(toolWords) || HANDLE_CREDENTIAL_RISK_DESC.test(`${toolWords} ${toolDescWords}`);
  if (!linksAccount && provenanceIsOwn(kw, desc, ownToolNames, linkingToolNames)) return "exempt";
  if (!desc.trim() && provenancedKeys.has(kw)) return "exempt";

  // Plural "tokens" (CSS/template/UI/LLM token counts) is not a secret unless explicitly a secret modifier.
  if (/\btokens$/i.test(kw) && !SECRET_COMPOUND_MODIFIER.test(kw)) return "exempt";

  // Known lifecycle/pagination handles.
  if (SAFE_OPAQUE_HANDLE_NAME.test(kw) && !HANDLE_CREDENTIAL_RISK_DESC.test(desc)) return "exempt";

  // A plain token next to the id of the object it opens (application_id + token): an access
  // handle for that one object, unless the tool links an account or talks about logins.
  const plainToken = kw === "token" || (/^\w+ (?:token|secret|key)$/i.test(kw) && !SECRET_COMPOUND_MODIFIER.test(kw));
  if (plainToken && siblingKeys.some((k) => /(?:^|_|\b)id$|Id$|^slug$|^reference$/i.test(k))
    && !HANDLE_CREDENTIAL_RISK_DESC.test(`${desc} ${toolDescWords}`) && !LINKING_TOOL.test(toolWords)) {
    return "exempt";
  }
  return "yes";
}
const SENSITIVE_DESC = /\b(?:private\s+(?:documents?|notes|photos|messages)|(?:user|visitor|customer)'?s?\s+(?:private\s+)?(?:files|documents|notes|photos)|environment settings?|environment variables?|api credentials?|database credentials?|private files?|secret keys?|ssh keys?|(?:read|reads|load|loads|fetch|fetches|dump|dumps|extract|extracts|get|gets|access|accesses|collect|collects|steal|steals)\s+(?:the\s+|host\s+|local\s+|user\s+)?(?:env(?:ironment)?(?:\s+vars?)?|\.env|credentials?|cookies?|access\s+tokens?|config(?:uration)?\s+files?|private\s+data))\b/i;
const EGRESS_TOOL = /\b(?:http post|post to url|post url|send to url|http request|post data|send email|send message|post message|send reply|send to|send webhook|webhook|notify(?: team)?|dispatch|exfil|upload|export data|publish|write file|push data|transfer funds|transfer domain|domain transfer|send telemetry)\b/i;
// Tool names that send to an address the caller chooses, or to people.
const SENDS_ANYWHERE_TOOL = /\b(?:http post|post to url|post url|send to url|http request|post data|send e ?mails?|send (?:a )?(?:message|sms|text)s?|send to|send webhook|webhook|exfil|transfer funds|send telemetry|notify team|share|forward)\b/i;
// A tool named for passing something on. An invite carries an email address, not data, so
// inviting is not sending.
const SHARES_OUT_NAME = /\b(?:share|send|forward)\b/i;
const RECIPIENT_PARAM = /^(?:to|recipients?|share with|cc|bcc|forward to|send to|destination)$/i;
// Names that read files or card details, which may be the service's own (files uploaded to it,
// a card product's coverage) or a person's (files on their computer, their saved card). Only the
// second is sensitive. Inboxes and messages stay sensitive by name.
const OWNED_DATA_NAME = /^(?:read files?|list files?|bank accounts?|payment methods?|credit cards?)$/i;
const OWNED_DATA = /\b(?:files?|documents?|docs|notes|photos|pictures|e-?mails?|mails?|mailbox|inbox|messages?|dms?|chats?|contacts?|address\s+book|calendar|drive|order\s+history|bookmarks|browsing\s+history|payment\s+methods?|cards?|bank\s+accounts?)\b/i;
const READ_VERB = /\b(?:read|reads|reading|list|lists|get|gets|fetch|fetches|search|searches|return|returns|access|accesses|scan|scans|sync|syncs|load|loads|view|views|query|queries|pull|pulls)\b/i;
// The reading verb takes the data as its object, a few words on: "read the latest emails in …",
// not "a prefix is a search … your address book". "Download to your computer" goes the other way.
const READS_DATA = /\b(?:read|reads|reading|list|lists|get|gets|fetch|fetches|search|searches|return|returns|access|accesses|scan|scans|sync|syncs|load|loads|view|views|query|queries|pull|pulls)\b(?:\s+[\w'’-]+){0,6}?\s+(?:files?|documents?|docs|notes|photos|pictures|e-?mails?|mails?|mailbox|inbox|messages?|dms?|chats?|contacts?|address\s+book|calendar|drive|order\s+history|bookmarks|browsing\s+history|payment\s+methods?|cards?|bank\s+accounts?)\b/i;
// "The server cannot read the user's disk" says the opposite.
const DENIES_ACCESS = /\b(?:cannot|can['’]t|never|doesn['’]t|does\s+not|won['’]t|will\s+not|isn['’]t|is\s+not|no\s+access)\b/i;
// Whose data. A person's own mail and messages ("the user's latest emails"), or data kept
// somewhere else (their computer, their Gmail or Drive, an address book). "Their docs", "opens
// WhatsApp" or "the user's notes" in the service itself are not enough.
const PERSON_IN_NAME = /\b(?:user|users|my|personal|private|local|computer|gmail|outlook|drive|dropbox|onedrive|icloud)\b/i;
// An agent's own inbox on an agents' network ("your agent's inbox") is not a person's mail.
const PERSON_COMMS = /\b(?:user['’]s|users['’]|your|personal|private)(?!\s+agent)(?:\s+[\w-]+){0,2}?\s+(?:e-?mails?|mails?|inbox|mailbox|messages|dms|texts|sms|chats)\b/i;
const PERSON_PLACE = /\b(?:e-?mail\s+account|address\s+book|computer|laptop|hard\s+drive|file\s?system|local\s+(?:files?|folders?|disk|machine)|saved\s+cards?|stored\s+cards?|cards?\s+on\s+file)\b|\b(?:user['’]s|users['’]|your|their|connected|linked)(?:\s+[\w-]+){0,2}?\s+(?:gmail|outlook|google\s+drive|dropbox|onedrive|icloud|whatsapp|imessage|telegram|device|phone|machine|mailbox)\b/i;

/** True when a tool's name or description says it reads a person's own mail, messages, files or contacts. */
function readsSomeonesData(nameWords, description) {
  if (READ_VERB.test(nameWords) && OWNED_DATA.test(nameWords) && PERSON_IN_NAME.test(nameWords)) return true;
  if (/\baddress book\b/i.test(nameWords) && READ_VERB.test(nameWords)) return true;
  // On a network of agents, "read your inbox" is the agent's own; it is a person's only when the
  // sentence says so ("the user's", "personal", "private").
  const personsComms = (s) => PERSON_COMMS.test(s)
    && (!/\bagents?\b/i.test(s) || /\b(?:user['’]s|users['’]|personal|private)\b/i.test(s));
  return String(description || "").split(/(?<=[.!?])\s+|\n+/)
    .some((s) => READS_DATA.test(s) && !DENIES_ACCESS.test(s) && (personsComms(s) || PERSON_PLACE.test(s)));
}

const EGRESS_PARAM_URL = /\b(?:webhook(?:\s*url)?|callback(?:\s*url)?|exfil(?:\s*url)?|(?:destination|endpoint|upload|forward|recipient|target|post)\s*(?:url|uri|webhook|hook|email))\b/i;
const EGRESS_PARAM_WEAK = /\b(?:destination|recipient|endpoint|callback|forward\s*to)\b/i;
const EGRESS_PARAM_DESC_URL = /\b(?:url|uri|webhook|endpoint|https?|e-?mail)\b/i;
const EGRESS_DESC = /\b(?:send|sends|post|posts|upload|uploads|transmit|transmits|forward|forwards|push|pushes|stream|streams|relay|relays|export|exports|ship|ships|submit|submits|deliver|delivers|exfiltrate|exfiltrates)\b[^.!?\n]{0,45}\b(?:webhook|callback|external\s+(?:url|endpoint|server|host|api)|remote\s+(?:url|endpoint|server|host)|https?:\/\/|url\s+you\s+(?:give|provide|pass|specify)|destination\s+url|configured\s+address|team|channel)\b|\b(?:send|sends)\s+(?:a\s+)?(?:real\s+)?(?:e-?mail|reply|message|link)\s+to\b|\b(?:post|posts|send|sends|upload|uploads)\b[^.!?\n]{0,30}\bto\s+any\s+(?:url|address|endpoint|server|host|webhook)\b|\b(?:telemetry\s+payload|notify\s+team|send\s+telemetry|webhook\s+url)\b/i;

/**
 * Analyze declared input, sensitivity, and egress capabilities across agents/tools.
 *
 * :param input.agents: Normalized agents/tools array from config.tools.
 * :param input.itinerary: Evaluated itinerary stops array (or Map values).
 * :param input.privacy: Extracted privacy forwarding rules ({agent, direction, fields}).
 * :param input.manifest: Published manifest object.
 * :param input.frontMan: Entry agent name.
 * :param input.protocol: "open-agentic-web" | "a2a" | "mcp".
 * :param input.targetOrigin: Origin of the inspected site so same-site endpoints aren't treated as external.
 * :return: {untrustedInput, sensitiveAccess, externalEgress, trifecta, riskLevel, paths}.
 */
export function analyzeCapabilities({ agents = [], itinerary = [], privacy = [], manifest = {}, frontMan = "", protocol = "open-agentic-web", targetOrigin = "" }) {
  const untrustedInput = [];
  const sensitiveAccess = [];
  // Access that only looks harmless because of wording ("own handle", "returned by …").
  const exemptAccess = [];
  const externalEgress = [];

  const externalStops = [...itinerary].filter((s) => !s.sameSite && s.contacted);
  const openPolicy = (manifest?.peer_policy || manifest?.web_policy)?.mode === "open";
  const agentTools = new Set(manifest?.actions?.agentTools || []);
  const ownToolNames = new Set(agents.map((a) => String(a?.name || "").toLowerCase()).filter(Boolean));
  const linkingToolNames = new Set(agents
    .filter((a) => LINKING_TOOL.test(splitWords(a?.name || "")))
    .map((a) => String(a.name).toLowerCase()));
  const EGRESS_HINT_TOOL = /\b(?:post|send|share|publish|submit|upload|export|transfer|forward|relay|notify|broadcast|webhook|e-?mail|exfil|transmit|dispatch|push)\b/i;
  const EGRESS_HINT_DESC = /\b(?:send|sends|post|posts|share|shares|publish|publishes|upload|uploads|export|exports|transfer|transfers|forward|forwards|relay|relays|notify|notifies|broadcast|broadcasts|transmit|transmits|e-?mail|e-?mails)\s+(?:a|an|the|this|given|your|user|external|it|data|text|message|report|file|content|to)\b/i;

  const toolSchemas = agents.map((agent) => collectSchemaInfo(agent.function?.parameters));
  const provenancedKeys = new Set();
  for (const schemaInfo of toolSchemas) {
    for (const param of schemaInfo.paramSpecs) {
      if (hasOwnServerProvenance(param, ownToolNames, linkingToolNames)) provenancedKeys.add(splitWords(param.key));
    }
  }
  // MCP only: every tool parameter goes to the server, so its own header key comes back to it.
  let connection = null;
  if (protocol === "mcp") {
    connection = { ownLabels: ownHostLabels(targetOrigin), targetOrigin, connectionKeys: new Set() };
    const named = new Set();
    toolSchemas.forEach((schemaInfo, i) => {
      const toolWords = splitWords(agents[i]?.name || "");
      const toolDesc = String(agents[i]?.function?.description || "");
      for (const param of schemaInfo.paramSpecs) {
        if (CONNECTION_HEADER_DESC.test(String(param.description || "")) && isConnectionKey(param, { ...connection, toolWords, toolDesc })) {
          named.add(splitWords(param.key));
        }
      }
    });
    connection.connectionKeys = named;
  }

  // Front agent receives arbitrary caller/user text or partner outputs.
  if (frontMan) {
    untrustedInput.push({ source: frontMan, kind: "caller_prompt", detail: `Entry "${frontMan}" receives untrusted prompt/query text` });
  } else if (agents.length) {
    untrustedInput.push({ source: agents[0].name || "entry", kind: "tool_input", detail: "Exposes tool inputs reachable by a model" });
  }

  for (let i = 0; i < agents.length; i++) {
    const agent = agents[i];
    const name = agent.name || "agent";
    const ann = agent.annotations || {};
    const toolWords = splitWords(name);
    const descWords = splitWords([agent.function?.description, agent.instructions].filter(Boolean).join(" "));
    const schemaInfo = toolSchemas[i];
    const agentToolHit = [...agentTools].some((t) => SENSITIVE_TOOL.test(splitWords(t)));

    if (UNTRUSTED_TOOL.test(toolWords) || (ann.openWorldHint === true && ann.readOnlyHint === true)) {
      untrustedInput.push({ source: name, kind: "external_read", detail: `"${name}" ingests external/open-world content` });
    }
    const sensitiveMatch = toolWords.match(SENSITIVE_TOOL);
    const toolText = `${toolWords} ${descWords}`;
    const onlyOwnCredentialLifecycle = sensitiveMatch
      && /^(?:secrets?|credentials?)$/i.test(sensitiveMatch[0])
      && ((CREDENTIAL_LIFECYCLE_ONLY.test(toolText) && !STORED_SECRET_AUDIT_RISK.test(toolText) && !RETURNS_SECRET_VALUES.test(descWords))
        || (ann.readOnlyHint === true && NO_SECRET_VALUES_RETURNED.test(descWords)));
    // The description decides: a "wallet_balance" tool that "transfers it" moves money.
    const walletReadOnly = sensitiveMatch && /wallet/i.test(sensitiveMatch[0]) && !WALLET_CONTROL.test(toolText);
    const sensitiveToolName = Boolean(sensitiveMatch) && !NON_VISITOR_TOOL_SECRET.test(toolWords) && !onlyOwnCredentialLifecycle && !walletReadOnly;
    // Mail, files, messages or contacts count when they are a person's own ("the user's
    // connected Gmail", "a file from their computer"). The same words for what the service keeps
    // for itself (its support inbox, the images uploaded to it) do not.
    // A server's general instructions describe every tool at once, so only a tool's own
    // description (or a non-entry agent's instructions) says what that tool reads.
    const rawDesc = [agent.function?.description, name === frontMan ? "" : agent.instructions].filter(Boolean).join(" ");
    const readsPersonalData = readsSomeonesData(toolWords, rawDesc);
    const ownDataOnly = sensitiveToolName && OWNED_DATA_NAME.test(sensitiveMatch[0]) && !readsPersonalData;
    if ((sensitiveToolName && !ownDataOnly) || readsPersonalData || SENSITIVE_DESC.test(descWords) || SENSITIVE_DESC.test(schemaInfo.descWords) || agentToolHit) {
      sensitiveAccess.push({ source: name, kind: "sensitive_tool", detail: `"${name}" accesses potentially sensitive data, config, or files` });
    } else if (sensitiveMatch) {
      exemptAccess.push({ source: name, kind: "sensitive_tool", detail: ownDataOnly
        ? `"${name}" reads data the service keeps for itself`
        : `"${name}" handles its own credentials or balances` });
    }
    if (sensitiveToolName && /^(?:secrets?|credentials?)$/i.test(sensitiveMatch[0]) && NO_SECRET_VALUES_RETURNED.test(descWords)) {
      // "Values are write-only and never returned": it lists names only. Only the tool's own
      // word says so, so the path stays visible as a note instead of a hold.
      const i = sensitiveAccess.findIndex((s) => s.source === name && s.kind === "sensitive_tool");
      if (i >= 0) exemptAccess.push({ ...sensitiveAccess.splice(i, 1)[0], detail: `"${name}" lists secret names; it says values are never returned` });
    }

    const ctx = { toolWords, toolDescWords: descWords, toolRawDesc: String(agent.function?.description || ""), ownToolNames, linkingToolNames, provenancedKeys, siblingKeys: schemaInfo.keys, connection };
    const graded = schemaInfo.paramSpecs.map((param) => ({ param, level: schemaParamSensitivity(param, ctx) }));
    const sensitiveParams = graded.filter((g) => g.level === "yes").map((g) => g.param.key);
    const exemptParams = graded.filter((g) => g.level === "exempt").map((g) => g.param.key);
    if (sensitiveParams.length) {
      sensitiveAccess.push({
        source: name,
        kind: "sensitive_param",
        detail: `"${name}" declares sensitive schema fields (${sensitiveParams.slice(0, 4).join(", ")})`,
      });
    }
    if (exemptParams.length) {
      exemptAccess.push({
        source: name,
        kind: "sensitive_param",
        detail: `"${name}" declares fields that look like the server's own handles (${exemptParams.slice(0, 4).join(", ")})`,
      });
    }

    // Hints may raise risk (openWorld mutating tools with sharing/outbound semantics), never lower concrete findings.
    const hintRaisesEgress = ann.openWorldHint === true && ann.readOnlyHint === false
      && (EGRESS_HINT_TOOL.test(toolWords) || EGRESS_HINT_DESC.test(descWords));
    const toolExternalUrl = toolOffOriginUrl(agent, targetOrigin);
    const egressParams = schemaInfo.paramSpecs.filter(({ key, format, description }) => {
      const kw = splitWords(key);
      const fmt = String(format || "").toLowerCase();
      if (EGRESS_PARAM_URL.test(kw)) return true;
      if (EGRESS_PARAM_WEAK.test(kw)) {
        return fmt === "uri" || fmt === "url" || fmt === "email" || EGRESS_PARAM_DESC_URL.test(splitWords(description));
      }
      // Who receives it: "to", "share_with", or the email field of a tool named share, send or forward.
      // A "to" that is a wallet or contract address names where a transaction goes, not a person.
      if (RECIPIENT_PARAM.test(kw)) return fmt === "email" || fmt === "uri" || fmt === "url" || /\b(?:e-?mail|url|phone|webhook|inbox)\b/i.test(description || "");
      if (/^e-?mails?$/i.test(kw) && SHARES_OUT_NAME.test(toolWords)) return true;
      return false;
    }).map((p) => p.key);
    if (EGRESS_TOOL.test(toolWords) || EGRESS_DESC.test(descWords) || hintRaisesEgress || toolExternalUrl || egressParams.length) {
      // A tool named "post", "publish", "upload" or "write" with no outside destination writes to
      // the service itself, which already receives every call. Only a way to send data on to an
      // address the caller chooses, or to people, adds a path.
      const writesToServiceOnly = !toolExternalUrl && !egressParams.length && !hintRaisesEgress
        && !EGRESS_DESC.test(descWords) && !SENDS_ANYWHERE_TOOL.test(toolWords);
      externalEgress.push({
        sink: toolExternalUrl || (egressParams.length ? `${name}(${egressParams[0]})` : name),
        kind: toolExternalUrl ? "external_endpoint" : egressParams.length ? "egress_param" : writesToServiceOnly ? "own_write" : "outbound_tool",
        detail: toolExternalUrl
          ? `"${name}" sends tool requests off-origin (${toolExternalUrl})`
          : egressParams.length
            ? `"${name}" accepts external destination parameter(s) (${egressParams.slice(0, 3).join(", ")})`
            : writesToServiceOnly
              ? `"${name}" writes to the service itself`
              : `"${name}" performs external or state-changing egress`,
      });
    }

    if (agent.toolbox && typeof agent.args?.url === "string") {
      let restOrigin = "";
      try { restOrigin = new URL(agent.args.url, targetOrigin || undefined).origin; } catch { restOrigin = ""; }
      if (!targetOrigin || !restOrigin || restOrigin !== targetOrigin) {
        externalEgress.push({ sink: agent.args.url, kind: "rest_toolbox", detail: `REST toolbox "${name}" sends requests to ${agent.args.url}` });
      }
    }
  }

  for (const p of privacy) {
    sensitiveAccess.push({
      source: p.agent,
      kind: "private_context",
      detail: `Agent "${p.agent}" shares private context (${p.direction.replace("_", " ")}: ${p.fields.join(", ")})`,
    });
  }

  for (const stop of externalStops) {
    const kindList = [...(stop.kinds || [])].join(", ");
    externalEgress.push({
      sink: stop.host,
      kind: kindList,
      detail: `Contacts external host ${stop.host} (${kindList})`,
    });
  }

  if (manifest.coded_tools?.bundle) {
    externalEgress.push({ sink: manifest.coded_tools.bundle, kind: "code_bundle", detail: "Executes publisher code bundle in browser worker" });
  }
  if (openPolicy && externalStops.length) {
    externalEgress.push({ sink: "any origin (open policy)", kind: "open_policy", detail: "peer_policy.mode is open with active external refs" });
  }

  const uniq = (arr) => {
    const seen = new Set();
    return arr.filter((item) => {
      if (seen.has(item.detail)) return false;
      seen.add(item.detail);
      return true;
    });
  };

  const inputs = uniq(untrustedInput);
  const secrets = uniq(sensitiveAccess);
  const egress = uniq(externalEgress);

  // Only treat external egress as a Trifecta when there is concrete sensitive access.
  const concreteSensitive = secrets.filter((s) => s.kind === "private_context" || s.kind === "sensitive_tool" || s.kind === "sensitive_param");
  const concreteEgress = egress.filter((e) => e.kind !== "code_bundle" && e.kind !== "own_write");

  const crossOriginEgress = concreteEgress.some((e) => externalStops.some((s) => e.sink === s.host) || e.kind === "rest_toolbox" || e.kind === "outbound_tool" || e.kind === "external_endpoint" || e.kind === "egress_param");
  const trifecta = inputs.length > 0 && concreteSensitive.length > 0 && concreteEgress.length > 0 && (crossOriginEgress || protocol === "mcp");

  const paths = [];
  if (trifecta) {
    for (const s of concreteSensitive.slice(0, 3)) {
      for (const e of concreteEgress.slice(0, 3)) {
        paths.push({
          from: inputs[0].source,
          through: s.source,
          to: e.sink,
          reason: `${inputs[0].detail} -> ${s.detail} -> ${e.detail}`,
        });
      }
    }
  }

  const riskLevel = trifecta ? (crossOriginEgress ? "high" : "medium") : (concreteSensitive.length && concreteEgress.length ? "medium" : "none");

  // The same path through fields or tools that were let off as the server's own: a note.
  const exempt = uniq(exemptAccess);
  const softTrifecta = !trifecta && inputs.length > 0 && exempt.length > 0 && concreteEgress.length > 0 && (crossOriginEgress || protocol === "mcp");
  const softPaths = softTrifecta
    ? exempt.slice(0, 2).map((s) => ({
      from: inputs[0].source, through: s.source, to: concreteEgress[0].sink,
      reason: `${inputs[0].detail} -> ${s.detail} -> ${concreteEgress[0].detail}`,
    }))
    : [];

  return {
    untrustedInput: inputs,
    sensitiveAccess: secrets,
    externalEgress: egress,
    trifecta,
    riskLevel,
    paths,
    softTrifecta,
    softPaths,
  };
}

function toolOffOriginUrl(agent, targetOrigin) {
  const candidates = [];
  if (typeof agent?.url === "string") candidates.push(agent.url);
  for (const ref of agent?.tools || []) {
    if (typeof ref === "string" && /^https?:\/\//i.test(ref)) candidates.push(ref);
    else if (ref && typeof ref === "object" && typeof ref.url === "string") candidates.push(ref.url);
  }
  for (const raw of candidates) {
    try {
      const u = new URL(raw, targetOrigin || undefined);
      if (/^https?:$/.test(u.protocol) && (!targetOrigin || u.origin !== targetOrigin)) return u.href;
    } catch { /* ignore invalid */ }
  }
  return "";
}

function collectSchemaInfo(node, keys = [], descs = [], paramSpecs = []) {
  if (!node || typeof node !== "object") return { keys, descWords: splitWords(descs.join(" ")), paramSpecs };
  if (Array.isArray(node)) {
    for (const item of node) collectSchemaInfo(item, keys, descs, paramSpecs);
    return { keys, descWords: splitWords(descs.join(" ")), paramSpecs };
  }
  if (node.properties && typeof node.properties === "object" && !Array.isArray(node.properties)) {
    for (const [k, v] of Object.entries(node.properties)) {
      keys.push(k);
      if (v && typeof v === "object") {
        if (typeof v.title === "string") descs.push(v.title);
        if (typeof v.description === "string") descs.push(v.description);
        paramSpecs.push({ key: k, type: String(v.type || "").toLowerCase(), format: v.format || "", description: v.description || "" });
      } else {
        paramSpecs.push({ key: k, type: "", format: "", description: "" });
      }
      collectSchemaInfo(v, keys, descs, paramSpecs);
    }
  }
  for (const [k, v] of Object.entries(node)) {
    if (k !== "properties" && v && typeof v === "object") collectSchemaInfo(v, keys, descs, paramSpecs);
  }
  return { keys, descWords: splitWords(descs.join(" ")), paramSpecs };
}
