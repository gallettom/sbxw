// ── Setup → Secrets → Accounts: the model accounts (T-37) ──────────────────
//
// `GET /api/accounts` lists them in the person's order, the global claude.ai
// sign-in first (sbx's own: no button). A secret typed here (an API key, a
// Bedrock API key, a gateway's token) goes to the daemon once, which hands it
// to the macOS Keychain on stdin; the field is cleared at once and the secret
// never comes back: a row only says "stored in Keychain", or shows the
// reference text. A Vertex account keeps no secret (gcloud on the Mac).
// Sandboxes do not use accounts yet.
//
// The form draws itself from the daemon's `kinds`: each kind's fields, their
// notes, its secret's label, its mark. The shapes below are the daemon's
// (crates/core/src/accounts.rs), checked here first so a typo is said beside
// its field before anything is sent; the table they are tested on is
// tests/js/account-cases.json.

// BEGIN account rules
const ACCOUNT_LABEL_MAX = 40;
const ACCOUNT_LABEL_MARKS = " -_.,'()&+@#/:";
const ACCOUNT_REF_WORDS = 'not a reference sbxw takes: give a 1Password reference (op://vault/item/field, op://vault/item/section/field) or an AWS Secrets Manager ARN (arn:aws:secretsmanager:region:account:secret:name)';
const ACCOUNT_ACCESS_KEY_WORDS = 'An AWS access key would have to enter the sandbox, where the agent could read it. Use a Bedrock API key.';

function accountLabelOk(raw) {
  const t = String(raw ?? '').trim();
  const n = [...t].length;
  return n > 0 && n <= ACCOUNT_LABEL_MAX && [...t].every(c => /[\p{L}\p{N}]/u.test(c) || ACCOUNT_LABEL_MARKS.includes(c));
}

function accountKeyOk(raw) {
  const t = String(raw ?? '').trim();
  return t.length >= 8 && t.length <= 512 && /^[A-Za-z0-9][A-Za-z0-9\-_.+/=~]*$/.test(t);
}

function accountRefOk(raw) {
  const t = String(raw ?? '').trim();
  if (t.length > 1024) return false;
  if (t.startsWith('op://')) {
    const segs = t.slice(5).split('/');
    return segs.length >= 3 && segs.length <= 4 && segs.every(s => s.length > 0 && s.length <= 64
      && s !== '.' && s !== '..' && !s.startsWith(' ') && !s.endsWith(' ') && /^[A-Za-z0-9_. -]+$/.test(s));
  }
  return /^arn:(aws|aws-cn|aws-us-gov):secretsmanager:[a-z]{2}(-[a-z]+)+-[0-9]{1,2}:[0-9]{12}:secret:[A-Za-z0-9/_+=.@-]{1,512}$/.test(t);
}

// A gateway's token: an API key's alphabet (a JWT's dots too), up to 4096.
function accountTokenOk(raw) {
  const t = String(raw ?? '').trim();
  return t.length >= 8 && t.length <= 4096 && /^[A-Za-z0-9][A-Za-z0-9\-_.+/=~]*$/.test(t);
}

// An AWS access key id (AKIA or ASIA and 16 upper-case letters or digits) as a word of its own.
function accountHasAccessKeyId(raw) {
  return /(^|[^A-Za-z0-9])(AKIA|ASIA)[A-Z0-9]{16}($|[^A-Za-z0-9])/.test(String(raw ?? ''));
}

// A Bedrock API key: base64 and base64url characters, 16 to 4096, no prefix checked.
function accountBedrockKeyOk(raw) {
  const t = String(raw ?? '').trim();
  return !accountHasAccessKeyId(t) && t.length >= 16 && t.length <= 4096 && /^[A-Za-z0-9][A-Za-z0-9+/=\-_]*$/.test(t);
}

function accountBaseUrlOk(raw) {
  const t = String(raw ?? '').trim();
  const m = /^(https?):\/\/([^/:]*)(?::([^/]*))?(\/.*)?$/.exec(t);
  if (t.length > 200 || !m) return false;
  const [, scheme, host, port, path] = m;
  const labels = host.split('.');
  const hostOk = labels.length >= 2 && labels.every(l => l.length > 0 && l.length <= 63 && /^[a-z0-9-]+$/.test(l) && !l.startsWith('-') && !l.endsWith('-'));
  const portOk = port === undefined || (/^[1-9][0-9]{0,4}$/.test(port) && Number(port) <= 65535);
  const pathOk = path === undefined || /^[A-Za-z0-9\-._~/]*$/.test(path);
  return hostOk && portOk && pathOk && (scheme === 'https' || host === 'host.docker.internal');
}

function accountAwsRegionOk(raw) {
  const t = String(raw ?? '').trim();
  return t.length <= 32 && /^[a-z]{2}(-[a-z]+)+-[0-9]{1,2}$/.test(t);
}

function accountVertexRegionOk(raw) {
  const t = String(raw ?? '').trim();
  return t === 'global' || (t.length <= 32 && /^[a-z]{2,}-[a-z]+[0-9]{1,2}$/.test(t));
}

function accountProjectOk(raw) {
  return /^[a-z][a-z0-9-]{4,28}[a-z0-9]$/.test(String(raw ?? '').trim());
}

// A field's value against its kind's shape: '' when it fits, else the
// sentence said beside it (the daemon's words, never the value).
function accountFieldError(kind, name, raw) {
  const t = String(raw ?? '').trim();
  if (name === 'base_url') return accountBaseUrlOk(t) ? '' : 'A base URL is https://host[:port][/path] with a lower-case host (or http://host.docker.internal[:port][/path] for a gateway on this Mac): ASCII, at most 200 characters, no user, query or fragment.';
  if (name === 'region' && kind === 'bedrock') return accountAwsRegionOk(t) ? '' : 'An AWS region is two letters, words and a number, as eu-west-1 or us-gov-west-1.';
  if (name === 'region') return accountVertexRegionOk(t) ? '' : 'A Vertex AI region is global, or a Google Cloud region as europe-west1 or us-east5.';
  if (name === 'project') return accountProjectOk(t) ? '' : 'A Google Cloud project ID is 6 to 30 lower-case letters, digits and dashes, starting with a letter and not ending with a dash.';
  return '';
}

// A secret of a kind's shape: '' when it fits, else the sentence (never the value).
function accountSecretError(kind, raw) {
  if (kind === 'bedrock') {
    if (accountHasAccessKeyId(raw)) return ACCOUNT_ACCESS_KEY_WORDS;
    return accountBedrockKeyOk(raw) ? '' : 'A Bedrock API key is 16 to 4096 letters, digits and + / = - _, starting with a letter or a digit (paste it again).';
  }
  if (kind === 'gateway') return accountTokenOk(raw) ? '' : 'A gateway token is 8 to 4096 letters, digits and - _ . + / = ~, starting with a letter or a digit (paste it again).';
  return accountKeyOk(raw) ? '' : 'An API key is 8 to 512 letters, digits and - _ . + / = ~, starting with a letter or a digit (paste it again).';
}

// The provider marks: the one place their drawings live in the web UI.
// Copied unchanged (path data, colours, gradients; the root's paint moved
// onto a group, the title dropped) from the npm package
// @lobehub/icons-static-svg 1.107.0 (MIT licence for the package;
// https://github.com/lobehub/lobe-icons). The marks themselves are
// trademarks of their owners (Anthropic, Amazon Web Services, Google,
// OpenAI); the package's licence does not grant trademark rights. Colour
// variants where one exists (claude, aws, google-cloud, google-gemini),
// the plain one in the text colour otherwise (anthropic, openai). The
// gateway has no brand: sbxw's own glyph, in the icon set's style.
const ACCOUNT_MARKS = {
  "claude": '<path d="M4.709 15.955l4.72-2.647.08-.23-.08-.128H9.2l-.79-.048-2.698-.073-2.339-.097-2.266-.122-.571-.121L0 11.784l.055-.352.48-.321.686.06 1.52.103 2.278.158 1.652.097 2.449.255h.389l.055-.157-.134-.098-.103-.097-2.358-1.596-2.552-1.688-1.336-.972-.724-.491-.364-.462-.158-1.008.656-.722.881.06.225.061.893.686 1.908 1.476 2.491 1.833.365.304.145-.103.019-.073-.164-.274-1.355-2.446-1.446-2.49-.644-1.032-.17-.619a2.97 2.97 0 01-.104-.729L6.283.134 6.696 0l.996.134.42.364.62 1.414 1.002 2.229 1.555 3.03.456.898.243.832.091.255h.158V9.01l.128-1.706.237-2.095.23-2.695.08-.76.376-.91.747-.492.584.28.48.685-.067.444-.286 1.851-.559 2.903-.364 1.942h.212l.243-.242.985-1.306 1.652-2.064.73-.82.85-.904.547-.431h1.033l.76 1.129-.34 1.166-1.064 1.347-.881 1.142-1.264 1.7-.79 1.36.073.11.188-.02 2.856-.606 1.543-.28 1.841-.315.833.388.091.395-.328.807-1.969.486-2.309.462-3.439.813-.042.03.049.061 1.549.146.662.036h1.622l3.02.225.79.522.474.638-.079.485-1.215.62-1.64-.389-3.829-.91-1.312-.329h-.182v.11l1.093 1.068 2.006 1.81 2.509 2.33.127.578-.322.455-.34-.049-2.205-1.657-.851-.747-1.926-1.62h-.128v.17l.444.649 2.345 3.521.122 1.08-.17.353-.608.213-.668-.122-1.374-1.925-1.415-2.167-1.143-1.943-.14.08-.674 7.254-.316.37-.729.28-.607-.461-.322-.747.322-1.476.389-1.924.315-1.53.286-1.9.17-.632-.012-.042-.14.018-1.434 1.967-2.18 2.945-1.726 1.845-.414.164-.717-.37.067-.662.401-.589 2.388-3.036 1.44-1.882.93-1.086-.006-.158h-.055L4.132 18.56l-1.13.146-.487-.456.061-.746.231-.243 1.908-1.312-.006.006z" fill="#D97757" fill-rule="nonzero"/>',
  "anthropic": '<g fill="currentColor" fill-rule="evenodd"><path d="M13.827 3.52h3.603L24 20h-3.603l-6.57-16.48zm-7.258 0h3.767L16.906 20h-3.674l-1.343-3.461H5.017l-1.344 3.46H0L6.57 3.522zm4.132 9.959L8.453 7.687 6.205 13.48H10.7z"/></g>',
  "aws": '<g fill="currentColor" fill-rule="evenodd"><path d="M6.763 11.212c0 .296.032.535.088.71.064.176.144.368.256.576.04.063.056.127.056.183 0 .08-.048.16-.152.24l-.503.335a.383.383 0 01-.208.072c-.08 0-.16-.04-.239-.112a2.47 2.47 0 01-.287-.375 6.18 6.18 0 01-.248-.471c-.622.734-1.405 1.101-2.347 1.101-.67 0-1.205-.191-1.596-.574-.39-.384-.59-.894-.59-1.533 0-.678.24-1.23.726-1.644.487-.415 1.133-.623 1.955-.623.272 0 .551.024.846.064.296.04.6.104.918.176v-.583c0-.607-.127-1.03-.375-1.277-.255-.248-.686-.367-1.3-.367-.28 0-.568.031-.863.103-.295.072-.583.16-.862.272a2.4 2.4 0 01-.28.104.488.488 0 01-.127.023c-.112 0-.168-.08-.168-.247v-.391c0-.128.016-.224.056-.28a.597.597 0 01.224-.167 4.577 4.577 0 011.005-.36 4.84 4.84 0 011.246-.151c.95 0 1.644.216 2.091.647.44.43.662 1.085.662 1.963v2.586h.016zm-3.24 1.214c.263 0 .534-.048.822-.144a1.78 1.78 0 00.758-.51 1.27 1.27 0 00.272-.512c.047-.191.08-.423.08-.694v-.335a6.66 6.66 0 00-.735-.136 6.02 6.02 0 00-.75-.048c-.535 0-.926.104-1.19.32-.263.215-.39.518-.39.917 0 .375.095.655.295.846.191.2.47.296.838.296zm6.41.862c-.144 0-.24-.024-.304-.08-.064-.048-.12-.16-.168-.311L7.586 6.726a1.398 1.398 0 01-.072-.32c0-.128.064-.2.191-.2h.783c.151 0 .255.025.31.08.065.048.113.16.16.312l1.342 5.284 1.245-5.284c.04-.16.088-.264.151-.312a.549.549 0 01.32-.08h.638c.152 0 .256.025.32.08.063.048.12.16.151.312l1.261 5.348 1.381-5.348c.048-.16.104-.264.16-.312a.52.52 0 01.311-.08h.743c.127 0 .2.065.2.2 0 .04-.009.08-.017.128a1.137 1.137 0 01-.056.2l-1.923 6.17c-.048.16-.104.263-.168.311a.51.51 0 01-.303.08h-.687c-.15 0-.255-.024-.32-.08-.063-.056-.119-.16-.15-.32L12.32 7.747l-1.23 5.14c-.04.16-.087.264-.15.32-.065.056-.177.08-.32.08l-.686.001zm10.256.215c-.415 0-.83-.048-1.229-.143-.399-.096-.71-.2-.918-.32-.128-.071-.215-.151-.247-.223a.563.563 0 01-.048-.224v-.407c0-.167.064-.247.183-.247.048 0 .096.008.144.024.048.016.12.048.2.08.271.12.566.215.878.279.32.064.63.096.95.096.502 0 .894-.088 1.165-.264a.86.86 0 00.415-.758.777.777 0 00-.215-.559c-.144-.151-.416-.287-.807-.415l-1.157-.36c-.583-.183-1.014-.454-1.277-.813a1.902 1.902 0 01-.4-1.158c0-.335.073-.63.216-.886.144-.255.335-.479.575-.654.24-.184.51-.32.83-.415.32-.096.655-.136 1.006-.136.175 0 .36.008.535.032.183.024.35.056.518.088.16.04.312.08.455.127.144.048.256.096.336.144a.69.69 0 01.24.2.43.43 0 01.071.263v.375c0 .168-.064.256-.184.256a.83.83 0 01-.303-.096 3.652 3.652 0 00-1.532-.311c-.455 0-.815.071-1.062.223-.248.152-.375.383-.375.71 0 .224.08.416.24.567.16.152.454.304.877.44l1.134.358c.574.184.99.44 1.237.767.247.327.367.702.367 1.117 0 .343-.072.655-.207.926a2.157 2.157 0 01-.583.703c-.248.2-.543.343-.886.447-.36.111-.734.167-1.142.167z"/><path d="M.378 15.475c3.384 1.963 7.56 3.153 11.877 3.153 2.914 0 6.114-.607 9.06-1.852.44-.2.814.287.383.607-2.626 1.94-6.442 2.969-9.722 2.969-4.598 0-8.74-1.7-11.87-4.526-.247-.223-.024-.527.272-.351zm23.531-.2c.287.36-.08 2.826-1.485 4.007-.215.184-.423.088-.327-.151l.175-.439c.343-.88.802-2.198.52-2.555-.336-.43-2.22-.207-3.074-.103-.255.032-.295-.192-.063-.36 1.5-1.053 3.967-.75 4.254-.399z" fill="#F90"/></g>',
  "google-cloud": '<path d="M15.961 7.327l2.086-2.086.14-.879C14.384.905 8.34 1.297 4.913 5.18A9.643 9.643 0 002.88 8.991l.747-.105 4.172-.688.322-.33c1.856-2.038 4.994-2.312 7.137-.578l.703.037z" fill="#EA4335"/><path d="M21.02 8.93a9.399 9.399 0 00-2.834-4.568L15.258 7.29a5.204 5.204 0 011.91 4.129v.52a2.606 2.606 0 012.607 2.605c0 1.44-1.167 2.577-2.606 2.577h-5.22l-.512.556v3.126l.513.49h5.219c3.743.03 6.802-2.952 6.83-6.695a6.778 6.778 0 00-2.98-5.668z" fill="#4285F4"/><path d="M6.738 21.293h5.212v-4.172H6.738c-.371 0-.731-.08-1.069-.234l-.74.227-2.1 2.086-.183.71a6.763 6.763 0 004.092 1.383z" fill="#34A853"/><path d="M6.738 7.759A6.778 6.778 0 002.646 19.91l3.023-3.023a2.606 2.606 0 113.448-3.448l3.023-3.023a6.771 6.771 0 00-5.402-2.657z" fill="#FBBC05"/>',
  "openai": '<g fill="currentColor" fill-rule="evenodd"><path d="M9.205 8.658v-2.26c0-.19.072-.333.238-.428l4.543-2.616c.619-.357 1.356-.523 2.117-.523 2.854 0 4.662 2.212 4.662 4.566 0 .167 0 .357-.024.547l-4.71-2.759a.797.797 0 00-.856 0l-5.97 3.473zm10.609 8.8V12.06c0-.333-.143-.57-.429-.737l-5.97-3.473 1.95-1.118a.433.433 0 01.476 0l4.543 2.617c1.309.76 2.189 2.378 2.189 3.948 0 1.808-1.07 3.473-2.76 4.163zM7.802 12.703l-1.95-1.142c-.167-.095-.239-.238-.239-.428V5.899c0-2.545 1.95-4.472 4.591-4.472 1 0 1.927.333 2.712.928L8.23 5.067c-.285.166-.428.404-.428.737v6.898zM12 15.128l-2.795-1.57v-3.33L12 8.658l2.795 1.57v3.33L12 15.128zm1.796 7.23c-1 0-1.927-.332-2.712-.927l4.686-2.712c.285-.166.428-.404.428-.737v-6.898l1.974 1.142c.167.095.238.238.238.428v5.233c0 2.545-1.974 4.472-4.614 4.472zm-5.637-5.303l-4.544-2.617c-1.308-.761-2.188-2.378-2.188-3.948A4.482 4.482 0 014.21 6.327v5.423c0 .333.143.571.428.738l5.947 3.449-1.95 1.118a.432.432 0 01-.476 0zm-.262 3.9c-2.688 0-4.662-2.021-4.662-4.519 0-.19.024-.38.047-.57l4.686 2.71c.286.167.571.167.856 0l5.97-3.448v2.26c0 .19-.07.333-.237.428l-4.543 2.616c-.619.357-1.356.523-2.117.523zm5.899 2.83a5.947 5.947 0 005.827-4.756C22.287 18.339 24 15.84 24 13.296c0-1.665-.713-3.282-1.998-4.448.119-.5.19-.999.19-1.498 0-3.401-2.759-5.947-5.946-5.947-.642 0-1.26.095-1.88.31A5.962 5.962 0 0010.205 0a5.947 5.947 0 00-5.827 4.757C1.713 5.447 0 7.945 0 10.49c0 1.666.713 3.283 1.998 4.448-.119.5-.19 1-.19 1.499 0 3.401 2.759 5.946 5.946 5.946.642 0 1.26-.095 1.88-.309a5.96 5.96 0 004.162 1.713z"/></g>',
  "google-gemini": '<path d="M20.616 10.835a14.147 14.147 0 01-4.45-3.001 14.111 14.111 0 01-3.678-6.452.503.503 0 00-.975 0 14.134 14.134 0 01-3.679 6.452 14.155 14.155 0 01-4.45 3.001c-.65.28-1.318.505-2.002.678a.502.502 0 000 .975c.684.172 1.35.397 2.002.677a14.147 14.147 0 014.45 3.001 14.112 14.112 0 013.679 6.453.502.502 0 00.975 0c.172-.685.397-1.351.677-2.003a14.145 14.145 0 013.001-4.45 14.113 14.113 0 016.453-3.678.503.503 0 000-.975 13.245 13.245 0 01-2.003-.678z" fill="#3186FF"/><path d="M20.616 10.835a14.147 14.147 0 01-4.45-3.001 14.111 14.111 0 01-3.678-6.452.503.503 0 00-.975 0 14.134 14.134 0 01-3.679 6.452 14.155 14.155 0 01-4.45 3.001c-.65.28-1.318.505-2.002.678a.502.502 0 000 .975c.684.172 1.35.397 2.002.677a14.147 14.147 0 014.45 3.001 14.112 14.112 0 013.679 6.453.502.502 0 00.975 0c.172-.685.397-1.351.677-2.003a14.145 14.145 0 013.001-4.45 14.113 14.113 0 016.453-3.678.503.503 0 000-.975 13.245 13.245 0 01-2.003-.678z" fill="url(#lobe-icons-gemini-0-_R_0_)"/><path d="M20.616 10.835a14.147 14.147 0 01-4.45-3.001 14.111 14.111 0 01-3.678-6.452.503.503 0 00-.975 0 14.134 14.134 0 01-3.679 6.452 14.155 14.155 0 01-4.45 3.001c-.65.28-1.318.505-2.002.678a.502.502 0 000 .975c.684.172 1.35.397 2.002.677a14.147 14.147 0 014.45 3.001 14.112 14.112 0 013.679 6.453.502.502 0 00.975 0c.172-.685.397-1.351.677-2.003a14.145 14.145 0 013.001-4.45 14.113 14.113 0 016.453-3.678.503.503 0 000-.975 13.245 13.245 0 01-2.003-.678z" fill="url(#lobe-icons-gemini-1-_R_0_)"/><path d="M20.616 10.835a14.147 14.147 0 01-4.45-3.001 14.111 14.111 0 01-3.678-6.452.503.503 0 00-.975 0 14.134 14.134 0 01-3.679 6.452 14.155 14.155 0 01-4.45 3.001c-.65.28-1.318.505-2.002.678a.502.502 0 000 .975c.684.172 1.35.397 2.002.677a14.147 14.147 0 014.45 3.001 14.112 14.112 0 013.679 6.453.502.502 0 00.975 0c.172-.685.397-1.351.677-2.003a14.145 14.145 0 013.001-4.45 14.113 14.113 0 016.453-3.678.503.503 0 000-.975 13.245 13.245 0 01-2.003-.678z" fill="url(#lobe-icons-gemini-2-_R_0_)"/><defs><linearGradient gradientUnits="userSpaceOnUse" id="lobe-icons-gemini-0-_R_0_" x1="7" x2="11" y1="15.5" y2="12"><stop stop-color="#08B962"/><stop offset="1" stop-color="#08B962" stop-opacity="0"/></linearGradient><linearGradient gradientUnits="userSpaceOnUse" id="lobe-icons-gemini-1-_R_0_" x1="8" x2="11.5" y1="5.5" y2="11"><stop stop-color="#F94543"/><stop offset="1" stop-color="#F94543" stop-opacity="0"/></linearGradient><linearGradient gradientUnits="userSpaceOnUse" id="lobe-icons-gemini-2-_R_0_" x1="3.5" x2="17.5" y1="13.5" y2="12"><stop stop-color="#FABC12"/><stop offset=".46" stop-color="#FABC12" stop-opacity="0"/></linearGradient></defs>',
};
const ACCOUNT_GATEWAY_MARK = '<g fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M2.5 14V7.5a5.5 5.5 0 0 1 11 0V14"/><path d="M1.5 14h13M5 10.5h5.5M8.5 8.5l2 2-2 2"/></g>';
let accountMarkSeq = 0;

// A mark as inline SVG, 16 px, hidden from screen readers (its name is
// written beside it). Gradient ids are made unique per drawing, so two
// copies on one page never borrow each other's.
function accountMarkSvg(mark) {
  if (mark === 'gateway') return `<svg class="acct-mark" viewBox="0 0 16 16" width="16" height="16" aria-hidden="true">${ACCOUNT_GATEWAY_MARK}</svg>`;
  const body = ACCOUNT_MARKS[mark];
  if (!body) return '';
  const n = ++accountMarkSeq;
  const own = body.replace(/id="([^"]+)"/g, `id="$1-${n}"`).replace(/url\(#([^)]+)\)/g, `url(#$1-${n})`);
  return `<svg class="acct-mark" viewBox="0 0 24 24" width="16" height="16" aria-hidden="true">${own}</svg>`;
}

// What a row says of where its secret is: never a value. The parameters
// (not secret) come first: "eu-west-1 · stored in Keychain".
function accountWhere(a) {
  const s = a.secret || {};
  const params = ['base_url', 'project', 'region'].map(k => a[k]).filter(Boolean);
  const where = s.at === 'sbx' ? "sbx's sign-in, used by every sandbox"
    : s.at === 'gcloud' ? (s.words || 'No secret stored: the token will come from gcloud on this Mac.')
    : s.at === 'reference' ? (s.reference || 'a reference')
    : a.present === true ? 'stored in Keychain'
    : a.present === false ? 'not found in the Keychain'
    : 'in the Keychain (not checked)';
  return [...params, where].join(' · ');
}

// One row of the list, as HTML; `i` is its place among the stored ones and
// `n` how many there are (for the move buttons).
function accountRow(a, i, n) {
  const where = accountWhere(a);
  const missing = a.secret?.at === 'keychain' && a.present === false;
  const kind = `${a.kind_label || a.kind}${a.provider_label ? ` · ${a.provider_label}` : ''}`;
  const mark = accountMarkSvg(a.mark);
  if (a.global) {
    return `<div class="sec-item" data-account="${escHtml(a.id)}">
      <span class="acct-pos">1</span>
      ${mark}<span class="sec-name">${escHtml(a.label)}</span>
      <span class="sec-scope">${escHtml(kind)}</span>
      <span class="sec-hosts">${escHtml(where)}</span>
      <span class="sec-scope">always first</span>
    </div>`;
  }
  return `<div class="sec-item" data-account="${escHtml(a.id)}">
      <span class="acct-pos">${i + 2}</span>
      ${mark}<span class="sec-name">${escHtml(a.label)}</span>
      <span class="sec-scope">${escHtml(kind)}</span>
      <span class="sec-hosts${missing ? ' acct-missing' : ''}" title="${escHtml(where)}">${escHtml(where)}</span>
      <span class="sec-scope">${a.may_propose ? 'may be proposed' : 'not proposed'}</span>
      <button class="mac-btn acct-move" data-act="up" ${i === 0 ? 'disabled' : ''} aria-label="Move ${escHtml(a.label)} up" title="Move up">↑</button>
      <button class="mac-btn acct-move" data-act="down" ${i === n - 1 ? 'disabled' : ''} aria-label="Move ${escHtml(a.label)} down" title="Move down">↓</button>
      <button class="mac-btn" data-act="edit">Edit</button>
      <button class="mac-btn mac-btn-danger" data-act="rm">Remove</button>
    </div>`;
}

// The kind control's options: named with their provider ("OpenAI: API key")
// and grouped by it, greyed ones disabled with their reason.
function accountKindOptions(kinds) {
  const groups = [];
  for (const k of kinds) {
    let g = groups.find(x => x.provider === k.provider);
    if (!g) groups.push(g = { provider: k.provider, label: k.provider_label || k.provider, kinds: [] });
    g.kinds.push(k);
  }
  return groups.map(g => `<optgroup label="${escHtml(g.label)}">${g.kinds.map(k =>
    `<option value="${escHtml(k.kind)}" ${k.enabled ? '' : 'disabled'} title="${escHtml(k.reason || '')}">${escHtml(k.full_label || k.label)}${k.enabled ? '' : ' (not yet)'}</option>`).join('')}</optgroup>`).join('');
}

// One parameter field of a kind: its label, input, the note under it, and
// where its refusal is said. Values are the person's own, never a secret.
function accountParamField(f, value) {
  const id = `account-param-${f.name}`;
  return `<label class="sec-field acct-param" data-param="${escHtml(f.name)}"><span>${escHtml(f.label)}</span>
      <input id="${escHtml(id)}" class="field-input" spellcheck="false" autocomplete="off" placeholder="${escHtml(f.placeholder || '')}" value="${escHtml(value || '')}">
      <span class="acct-note">${escHtml(f.note || '')}</span>
      <span class="acct-field-error" role="alert"></span></label>`;
}
// END account rules

const accountList    = document.getElementById('accounts-list');
const accountCount   = document.getElementById('accounts-count');
const accountTitle   = document.getElementById('account-form-title');
const accountLabel   = document.getElementById('account-label');
const accountKind    = document.getElementById('account-kind');
const accountKindMark = document.getElementById('account-kind-mark');
const accountAtFld   = document.getElementById('account-at-field');
const accountAt      = document.getElementById('account-at');
const accountParams  = document.getElementById('account-params');
const accountKeyFld  = document.getElementById('account-key-field');
const accountKeyLbl  = document.getElementById('account-key-label');
const accountKey     = document.getElementById('account-key');
const accountKeyNote = document.getElementById('account-key-note');
const accountKeyErr  = document.getElementById('account-key-error');
const accountRefFld  = document.getElementById('account-ref-field');
const accountRef     = document.getElementById('account-ref');
const accountNoSecret = document.getElementById('account-no-secret');
const accountPropose = document.getElementById('account-propose');
const accountKcNote  = document.getElementById('account-keychain-note');
const accountGreyed  = document.getElementById('account-greyed');
const accountSave    = document.getElementById('account-save');
const accountCancel  = document.getElementById('account-cancel');
const accountError   = () => document.getElementById('github-error');

let accountsData = null;    // the last answer of GET /api/accounts
let accountEditing = null;  // the account being edited, or null

// A pill like the Mac tab's (github.js has the same for its cards).
const accountPill = (tone, text) => `<span class="mac-pill mac-pill-${tone}"><span class="mac-dot"></span>${escHtml(text)}</span>`;

// A key typed and not sent: the Secrets tab asks before closing.
function accountsDirty() { return !!accountKey.value; }
function accountsForget() { accountKey.value = ''; }

function accountKcAvailable() { return accountsData?.keychain?.available === true; }
function accountKindRow(kind) { return (accountsData?.kinds || []).find(k => k.kind === kind); }

// Show the fields of the chosen kind and only those: its parameters, where
// its secret is kept (none for Vertex), the key field or the reference field.
function accountShowKind() {
  const k = accountKindRow(accountKind.value) || {};
  accountKindMark.innerHTML = k.mark ? `${accountMarkSvg(k.mark)}<span>${escHtml(k.mark_label || '')}</span>` : '';
  accountParams.innerHTML = (k.fields || []).map(f => accountParamField(f, accountEditing?.[f.name])).join('');
  accountParams.classList.toggle('hidden', !(k.fields || []).length);
  const secret = k.secret || null;
  accountAtFld.classList.toggle('hidden', !secret);
  accountNoSecret.classList.toggle('hidden', !!secret);
  accountNoSecret.textContent = secret ? '' : (k.no_secret || 'No secret stored.');
  if (secret) {
    accountKeyLbl.textContent = accountEditing ? `New ${secret.label}` : secret.label;
    accountKeyNote.textContent = secret.note || '';
  }
  accountShowAt();
}

// Show the key field or the reference field, as the select says.
function accountShowAt() {
  const secret = !!accountKindRow(accountKind.value)?.secret;
  const ref = accountAt.value === 'reference';
  accountKeyFld.classList.toggle('hidden', !secret || ref);
  accountRefFld.classList.toggle('hidden', !secret || !ref);
  if (ref || !secret) accountKey.value = '';
  showNote(accountKeyErr, '');
}

function accountFormReset() {
  accountEditing = null;
  accountTitle.textContent = 'Add an account';
  accountSave.textContent = 'Add';
  accountCancel.classList.add('hidden');
  accountLabel.value = '';
  accountKey.value = '';
  accountRef.value = '';
  accountKind.disabled = false;
  const first = (accountsData?.kinds || []).find(k => k.enabled);
  if (first) accountKind.value = first.kind;
  accountPropose.checked = !!first?.may_propose;
  accountAt.value = accountKcAvailable() ? 'keychain' : 'reference';
  accountKey.placeholder = 'Paste it: it goes to the macOS Keychain';
  accountShowKind();
}

async function loadAccounts() {
  let r;
  try { r = await (await fetch('/api/accounts')).json(); }
  catch (e) { r = { ok: false, error: e.message }; }
  if (!r.ok) {
    accountList.innerHTML = `<p class="repo-note">${escHtml(r.error || 'Could not list the accounts')}</p>`;
    return;
  }
  accountsData = r;
  const all = r.accounts || [];
  const stored = all.filter(a => !a.global);
  accountCount.innerHTML = accountPill(stored.length ? 'ok' : 'off', `${all.length} ${all.length === 1 ? 'account' : 'accounts'}`);
  accountList.innerHTML = all.map(a => accountRow(a, stored.indexOf(a), stored.length)).join('');

  const kinds = r.kinds || [];
  accountKind.innerHTML = accountKindOptions(kinds);
  accountGreyed.innerHTML = kinds.filter(k => !k.enabled)
    .map(k => `<li><strong>${escHtml(k.full_label || k.label)}</strong>: ${escHtml(k.reason || 'not available')}</li>`).join('');

  // No Keychain here (not a Mac): only a reference.
  const kc = accountKcAvailable();
  accountAt.querySelector('option[value="keychain"]').disabled = !kc;
  showNote(accountKcNote, kc ? '' : (r.keychain?.reason || 'The macOS Keychain is not available on this machine.'));
  if (!accountEditing) accountFormReset();
}

function accountEdit(a) {
  accountEditing = a;
  accountTitle.textContent = `Edit ${a.label}`;
  accountSave.textContent = 'Save';
  accountCancel.classList.remove('hidden');
  accountLabel.value = a.label;
  accountKind.value = a.kind;
  accountKind.disabled = true;
  accountPropose.checked = !!a.may_propose;
  const ref = a.secret?.at === 'reference';
  accountAt.value = ref || !accountKcAvailable() ? 'reference' : 'keychain';
  accountRef.value = ref ? (a.secret.reference || '') : '';
  accountKey.value = '';
  accountKey.placeholder = ref ? 'Paste it: it goes to the macOS Keychain' : 'Leave empty to keep the stored one';
  accountShowKind();
  accountLabel.focus();
}

// Each refusal beside its field; true when every field fits.
function accountCheckFields(kind) {
  let ok = true;
  for (const el of accountParams.querySelectorAll('[data-param]')) {
    const e = accountFieldError(kind, el.dataset.param, el.querySelector('input').value);
    showNote(el.querySelector('.acct-field-error'), e);
    if (e) ok = false;
  }
  return ok;
}

// What the form sends, or the sentence that says why not.
function accountBody() {
  const label = accountLabel.value.trim();
  if (!accountLabelOk(label)) return { error: `A label is 1 to ${ACCOUNT_LABEL_MAX} letters, digits, spaces and - _ . , ' ( ) & + @ # / :` };
  const kind = accountEditing ? accountEditing.kind : accountKind.value;
  const k = accountKindRow(kind) || {};
  if (!accountCheckFields(kind)) return { error: 'A field above does not fit: its note says why.' };
  const body = { label, may_propose: accountPropose.checked };
  for (const el of accountParams.querySelectorAll('[data-param]')) {
    const v = el.querySelector('input').value.trim();
    if (!accountEditing || v !== (accountEditing[el.dataset.param] || '')) body[el.dataset.param] = v;
  }
  const wasRef = accountEditing?.secret?.at === 'reference';
  if (!k.secret) {
    if (!accountEditing) body.at = 'gcloud';
  } else if (accountAt.value === 'reference') {
    const reference = accountRef.value.trim();
    if (!accountRefOk(reference)) return { error: ACCOUNT_REF_WORDS };
    if (!accountEditing || !wasRef || reference !== accountEditing.secret.reference) Object.assign(body, { at: 'reference', reference });
  } else {
    const key = accountKey.value.trim();
    const needed = !accountEditing || wasRef;
    if (key || needed) {
      const e = accountSecretError(kind, key);
      showNote(accountKeyErr, e);
      if (e) return { error: e };
      Object.assign(body, { at: 'keychain', key });
    }
  }
  if (!accountEditing) body.kind = kind;
  return { body };
}

accountAt.addEventListener('change', accountShowAt);
accountKind.addEventListener('change', () => {
  const k = accountKindRow(accountKind.value);
  if (k && !accountEditing) accountPropose.checked = !!k.may_propose;
  accountKey.value = '';
  accountShowKind();
});
accountCancel.addEventListener('click', accountFormReset);
accountKey.addEventListener('keydown', e => { if (isEnterKey(e)) accountSave.click(); });

accountSave.addEventListener('click', async () => {
  const { body, error } = accountBody();
  if (error) { showNote(accountError(), error); return; }
  showNote(accountError(), '');
  accountSave.disabled = true;
  const url = accountEditing ? `/api/accounts/${encodeURIComponent(accountEditing.id)}/edit` : '/api/accounts/add';
  const r = await postJsonOrError(url, body);
  accountSave.disabled = false;
  // Cleared whatever the answer: a key is typed again rather than kept.
  accountKey.value = '';
  if (!r.ok) { showNote(accountError(), r.error || 'Could not save the account.'); return; }
  accountEditing = null;
  loadAccounts();
});

accountList.addEventListener('click', async e => {
  const btn = e.target.closest('[data-act]');
  if (!btn) return;
  const id = btn.closest('[data-account]')?.dataset.account;
  const stored = (accountsData?.accounts || []).filter(a => !a.global);
  const i = stored.findIndex(a => a.id === id);
  const a = stored[i];
  if (!a) return;
  showNote(accountError(), '');
  const path = `/api/accounts/${encodeURIComponent(a.id)}`;
  let r;
  if (btn.dataset.act === 'edit') { accountEdit(a); return; }
  if (btn.dataset.act === 'up' || btn.dataset.act === 'down') {
    r = await postJsonOrError(`${path}/edit`, { position: btn.dataset.act === 'up' ? i - 1 : i + 1 });
  } else if (btn.dataset.act === 'rm') {
    const what = a.secret?.at === 'keychain'
      ? 'Its secret is deleted from the macOS Keychain.'
      : a.secret?.at === 'gcloud' ? 'sbxw stored no secret for it.'
      : 'sbxw forgets the reference; the secret itself stays where it is.';
    if (!confirm(`Remove the account ${a.label}? ${what}`)) return;
    r = await postJsonOrError(`${path}/rm`, {});
    if (r.ok && accountEditing?.id === a.id) accountFormReset();
  }
  if (r && !r.ok) { showNote(accountError(), r.error || 'Could not change the account.'); return; }
  loadAccounts();
});
