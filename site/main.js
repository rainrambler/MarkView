/* LiteSee website — small, dependency-free enhancements. */
(() => {
  'use strict';

  const doc = document.documentElement;

  /* ------------------------------------------------------------ Mobile nav */
  const navToggle = document.querySelector('.nav-toggle');
  const nav = document.getElementById('site-nav');

  if (navToggle && nav) {
    const setNavOpen = (open) => {
      navToggle.setAttribute('aria-expanded', String(open));
      nav.classList.toggle('is-open', open);
    };

    navToggle.addEventListener('click', () => {
      setNavOpen(navToggle.getAttribute('aria-expanded') !== 'true');
    });

    nav.addEventListener('click', (event) => {
      if (event.target instanceof Element && event.target.closest('a')) setNavOpen(false);
    });

    document.addEventListener('click', (event) => {
      if (!(event.target instanceof Node)) return;
      if (!nav.contains(event.target) && !navToggle.contains(event.target)) setNavOpen(false);
    });

    document.addEventListener('keydown', (event) => {
      if (event.key === 'Escape' && nav.classList.contains('is-open')) {
        setNavOpen(false);
        navToggle.focus();
      }
    });

    window.addEventListener('resize', () => {
      if (window.innerWidth > 900) setNavOpen(false);
    });
  }

  /* ------------------------------------------------------------ Header state */
  const header = document.querySelector('.site-header');
  if (header) {
    const syncHeader = () => header.classList.toggle('is-scrolled', window.scrollY > 8);
    syncHeader();
    window.addEventListener('scroll', syncHeader, { passive: true });
  }

  /* ------------------------------------------------------------ Copy buttons */
  const copyText = async (text) => {
    if (navigator.clipboard && window.isSecureContext) {
      await navigator.clipboard.writeText(text);
      return;
    }

    // Fallback for file:// previews and older browsers.
    const helper = document.createElement('textarea');
    helper.value = text;
    helper.setAttribute('readonly', '');
    helper.style.position = 'fixed';
    helper.style.top = '-1000px';
    helper.style.opacity = '0';
    document.body.appendChild(helper);
    helper.select();
    const ok = document.execCommand('copy');
    helper.remove();
    if (!ok) throw new Error('Copy command was rejected');
  };

  document.querySelectorAll('[data-copy-target]').forEach((button) => {
    const original = button.textContent;
    let resetTimer;

    button.addEventListener('click', async () => {
      const target = document.querySelector(button.dataset.copyTarget);
      if (!target) return;

      const text = target.innerText.replace(/\r\n/g, '\n').replace(/\n+$/, '');
      button.setAttribute('aria-live', 'polite');

      try {
        await copyText(text);
        button.textContent = 'Copied!';
        button.classList.add('is-copied');
      } catch {
        button.textContent = 'Copy failed';
      }

      window.clearTimeout(resetTimer);
      resetTimer = window.setTimeout(() => {
        button.textContent = original;
        button.classList.remove('is-copied');
      }, 1800);
    });
  });

  /* ------------------------------------------------------------ Live checklist demo */
  const demoCheckboxes = document.querySelectorAll('.demo-task');
  if (demoCheckboxes.length) {
    const syncTask = (checkbox) => {
      const index = checkbox.dataset.task;
      const sourceToken = document.querySelector(`[data-task-source="${index}"]`);
      if (sourceToken) sourceToken.textContent = checkbox.checked ? '[x]' : '[ ]';
      const label = checkbox.closest('label');
      if (label) label.classList.toggle('is-done', checkbox.checked);
    };

    demoCheckboxes.forEach((checkbox) => {
      syncTask(checkbox);
      checkbox.addEventListener('change', () => syncTask(checkbox));
    });
  }

  /* ------------------------------------------------------------ Demo layout switch */
  const demo = document.querySelector('.demo-card');
  if (demo) {
    const layoutButtons = Array.from(demo.querySelectorAll('[data-layout-btn]'));

    layoutButtons.forEach((button) => {
      button.addEventListener('click', () => {
        const layout = button.dataset.layoutBtn;
        if (!layout) return;
        demo.dataset.layout = layout;
        layoutButtons.forEach((other) => {
          const active = other === button;
          other.classList.toggle('is-active', active);
          other.setAttribute('aria-pressed', String(active));
        });
      });
    });
  }

  /* ------------------------------------------------------------ Scroll reveal */
  const prefersReducedMotion = window.matchMedia('(prefers-reduced-motion: reduce)').matches;

  if ('IntersectionObserver' in window && !prefersReducedMotion) {
    doc.classList.add('reveal-ready');

    document.querySelectorAll('[data-stagger]').forEach((group) => {
      Array.from(group.querySelectorAll('.reveal')).forEach((item, index) => {
        item.style.animationDelay = `${Math.min(index * 60, 360)}ms`;
      });
    });

    const observer = new IntersectionObserver(
      (entries) => {
        entries.forEach((entry) => {
          if (!entry.isIntersecting) return;
          entry.target.classList.add('is-visible');
          observer.unobserve(entry.target);
        });
      },
      { rootMargin: '0px 0px -8% 0px', threshold: 0.08 }
    );

    document.querySelectorAll('.reveal').forEach((item) => observer.observe(item));
  }
})();
