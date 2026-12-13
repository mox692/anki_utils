const PROPS = PropertiesService.getScriptProperties();
const FB_LINE = /^FB-\d{8}-\d+$/;

function doPost(e) {
  let req;
  try {
    req = JSON.parse(e.postData.contents);
  } catch (_) {
    return json_({ ok: false, error: 'invalid JSON' });
  }
  if (!req.token || req.token !== PROPS.getProperty('API_TOKEN')) {
    return json_({ ok: false, error: 'unauthorized' });
  }

  const lock = LockService.getScriptLock();
  if (!lock.tryLock(30 * 1000)) return json_({ ok: false, error: 'busy' });
  try {
    switch (req.action) {
      case 'ping':                return json_({ ok: true, now: new Date().toISOString() });
      case 'updateVocabulary':    return json_(updateVocabulary_(req));
      case 'getApprovedFeedback': return json_(getApprovedFeedback_());
      case 'markImported':        return json_(markImported_(req.ids || []));
      default:                    return json_({ ok: false, error: 'unknown action: ' + req.action });
    }
  } catch (err) {
    console.error(err);
    return json_({ ok: false, error: String(err) });
  } finally {
    lock.releaseLock();
  }
}

function json_(obj) {
  return ContentService.createTextOutput(JSON.stringify(obj))
    .setMimeType(ContentService.MimeType.JSON);
}

// Apps Script は場合によって空の表セルを受け付けないため、代わりに '-' を使う。
const cell_ = (v) => (v === undefined || v === null || String(v).trim() === '') ? '-' : String(v);

function updateVocabulary_(req) {
  const items = req.items || [];
  const doc = DocumentApp.openById(PROPS.getProperty('VOCAB_DOC_ID'));
  const body = doc.getBody();
  body.clear();

  body.appendParagraph('Vocabulary (auto-generated — do not edit)')
      .setHeading(DocumentApp.ParagraphHeading.HEADING1);
  body.appendParagraph(`Deck: ${req.deck} · Synced: ${req.generated_at} · ${items.length} expressions`);

  const rows = [['Note ID', 'Expression', 'Meaning', 'Example', 'Anki score', 'Lapses', 'Added', 'Priority']];
  for (const it of items) {
    rows.push([it.note_id, it.expression, it.meaning, it.example, Math.round(it.score), it.lapses, it.added, it.priority].map(cell_));
  }
  body.appendTable(rows);
  doc.saveAndClose();
  return { ok: true, count: items.length };
}

// Feedback 行: "FB-YYYYMMDD-NN | status | original | improved | explanation | context"
function parseFeedbackLine_(text) {
  const parts = text.replace(/^[-*•\s]+/, '').split('|').map((s) => s.trim());
  if (parts.length < 5 || !FB_LINE.test(parts[0])) return null;
  return { id: parts[0], status: parts[1], original: parts[2], improved: parts[3],
           explanation: parts[4], context: parts[5] || '' };
}

function getApprovedFeedback_() {
  const body = DocumentApp.openById(PROPS.getProperty('LOG_DOC_ID')).getBody();
  const items = body.getParagraphs()                       // リスト項目も含む
    .map((p) => parseFeedbackLine_(p.getText()))
    .filter((fb) => fb && fb.status === 'approved');
  return { ok: true, items };
}

function markImported_(ids) {
  const wanted = new Set(ids);
  const doc = DocumentApp.openById(PROPS.getProperty('LOG_DOC_ID'));
  let updated = 0;
  for (const p of doc.getBody().getParagraphs()) {
    const fb = parseFeedbackLine_(p.getText());
    if (fb && wanted.has(fb.id) && fb.status === 'approved') {
      p.replaceText('\\|\\s*approved\\s*\\|', '| imported |');
      updated++;
    }
  }
  doc.saveAndClose();
  return { ok: true, updated };
}
