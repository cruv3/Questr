// Runtime.callFunctionOn in the main frame's isolated world. Credentials
// arrive as arguments. Only a fixed status string may leave this function.
(username, password, origin, company) => {
  const visible = el => el.checkVisibility({ opacityProperty: true, visibilityProperty: true })
    && el.getBoundingClientRect().width > 0 && el.getBoundingClientRect().height > 0;
  const matchesCompany = (entries, required) => {
    const keys = [...entries].filter(([key]) => key.toLowerCase() === 'company');
    if (!keys.length) return !required || company === null;
    return keys.length === 1 && keys[0][0] === 'company' && keys[0][1] === company;
  };
  const matchesSite = url => url.protocol === 'https:' && url.origin === origin
    && !url.username && !url.password;
  const signIn = /^(?:(?:sign|log)[ -]?in(?: now)?|(?:jetzt )?(?:anmelden|einloggen))$/i;
  const otherFlow = /register|registrier|signup|createaccount|accountcreat|kontoerstellen|bewerb|apply|application/i;
  const changePassword = /(?:new|reset|change|forgot)passwor[td]|passwor[td](?:reset|change|vergessen|ändern)/i;
  const buttonLabel = el => {
    const text = el instanceof HTMLInputElement ? el.value : el.innerText;
    return (text || el.ariaLabel || '').trim().replace(/\s+/g, ' ');
  };

  // Input handlers can replace fields or change where a form submits.
  // Recheck the page, destination and controls before every sensitive step.
  function inspect() {
    const page = new URL(location.href);
    if (window !== window.top || window.origin !== origin || !matchesSite(page)
        || !matchesCompany(page.searchParams, true)) return 'mismatch';
    const challenges = document.querySelectorAll(
      'input[autocomplete~="one-time-code"], input[name*="otp" i], input[name*="captcha" i], ' +
      'iframe[src*="captcha" i], iframe[src*="challenges.cloudflare.com" i], .g-recaptcha, .h-captcha, .cf-turnstile'
    );
    if ([...challenges].some(visible)) return 'challenge';

    const passwords = [...document.querySelectorAll('input[type="password"]')].filter(visible);
    const secret = passwords[0];
    const form = secret?.form;
    if (passwords.length !== 1 || !form || secret.autocomplete.includes('new-password')) return 'unsupported';
    const action = new URL(form.action);
    if (form.method !== 'post' || !matchesSite(action) || !matchesCompany(action.searchParams, false)
        || (form.target && form.target !== '_self') || document.querySelector('base[target]')) return 'mismatch';
    const markers = [form.id, form.name, page.pathname, action.pathname, secret.name, secret.id,
      form.querySelector('h1,h2,h3,legend')?.textContent].join(' ').replace(/[-_\s]/g, '');
    if (otherFlow.test(markers) || changePassword.test(markers)) return 'unsupported';

    const controls = [...form.elements];
    if (!matchesCompany(controls.map(el => [el.name || '', el.value]), false)) return 'mismatch';
    const fields = controls.filter(el => el.matches('input,textarea,select,button') && visible(el));
    const users = fields.filter(el => el instanceof HTMLInputElement && ['email', 'text', 'tel'].includes(el.type));
    const submits = fields.filter(el => el.type === 'submit');
    if (users.length !== 1 || submits.length !== 1) return 'unsupported';
    const user = users[0], button = submits[0];
    if (!signIn.test(buttonLabel(button))) return 'unsupported';
    if (['formaction', 'formmethod', 'formtarget', 'formnovalidate'].some(attr => button.hasAttribute(attr))) {
      return 'mismatch';
    }
    for (const field of fields) {
      if (field === user || field === secret || field === button) continue;
      if (field.type === 'button' && !signIn.test(buttonLabel(field))) continue;
      if (field.type === 'checkbox' && !field.required && !field.checked) continue;
      if (field.type === 'checkbox' && /remember|stay|keep|angemeldet|merken/i.test(field.name + field.id)) continue;
      return 'unsupported';
    }
    if (user.type !== 'email' && !/user|mail|login|benutzer|nutzer|kennung/i.test(
      [user.autocomplete, user.name, user.id, user.placeholder, user.ariaLabel].join(' ')
    )) return 'unsupported';
    if (user.matches(':disabled') || secret.matches(':disabled') || secret.readOnly
        || (user.readOnly && !user.value)) return 'unsupported';
    if (username !== null && user.value && user.value !== username) return 'mismatch';
    return { form, user, secret, button };
  }

  const set = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
  function fill(field, value) {
    set.call(field, value);
    field.dispatchEvent(new Event('input', { bubbles: true }));
    field.dispatchEvent(new Event('change', { bubbles: true }));
  }

  let clear;
  try {
    const first = inspect();
    if (typeof first === 'string') return first;
    const { user, secret, button } = first;
    if (secret.value) return 'unsupported';
    // The first pass has no credentials and does not touch the page.
    if (username === null) return 'ready';
    const unchanged = () => {
      const current = inspect();
      return current.form === first.form && current.user === user && current.secret === secret
        && current.button === button && user.value === username;
    };
    if (!user.value) fill(user, username);
    if (!unchanged() || secret.value) return 'unsupported';
    clear = secret;
    fill(secret, password);
    if (!unchanged() || secret.value !== password || button.matches(':disabled,[aria-disabled="true"]')
        || secret.form.matches(':invalid')) return 'unsupported';
    button.click();
    return 'submitted';
  } catch {
    return 'unsupported';
  } finally {
    // Native POST collects its data during click(). Clear even if a script
    // prevented navigation, so later snapshots cannot read the password.
    if (clear) {
      if (clear.isConnected && clear.type === 'password') fill(clear, '');
      set.call(clear, '');
    }
  }
}
