// Run in an isolated world. Return only counts, positions and fixed categories.
// Never read field values, validation messages, credentials or challenge tokens.
function (expected) {
  if (location.href !== expected) return;
  const visible = el => el.getClientRects().length > 0 && getComputedStyle(el).visibility === 'visible';
  const any = selector => [...document.querySelectorAll(selector)].some(visible);
  const fields = [...document.querySelectorAll('input, select, textarea')].filter(visible);
  const issues = [];
  const reasons = ['valueMissing', 'typeMismatch', 'patternMismatch', 'rangeUnderflow', 'rangeOverflow',
    'stepMismatch', 'tooLong', 'tooShort', 'badInput', 'customError'];
  fields.forEach((field, index) => {
    if (field.matches(':disabled, input[type=password], [autocomplete~="one-time-code"]')) return;
    const invalid = field.willValidate && !field.validity.valid;
    if (!invalid && field.getAttribute('aria-invalid') !== 'true') return;
    const reason = invalid ? reasons.find(key => field.validity[key]) : null;
    const type = ['number', 'tel', 'email', 'checkbox', 'radio', 'file', 'date'].includes(field.type)
      ? field.type : field.tagName.toLowerCase();
    issues.push({ position: index + 1, type, reason: reason || 'invalid' });
  });
  return {
    visibleFields: fields.length,
    issues: issues.slice(0, 20),
    issueCount: issues.length,
    disabledSubmit: any('button[type=submit i]:disabled, form button:not([type]):disabled, input[type=submit i]:disabled, [type=submit i][aria-disabled=true]'),
    busyIndicator: any('[aria-busy=true], progress:indeterminate, [role=progressbar]:not([aria-valuenow="100"])'),
    verificationHint: any('.cf-turnstile, .g-recaptcha, .h-captcha, iframe[src*="challenges.cloudflare.com" i], iframe[src*="captcha" i]'),
  };
}
