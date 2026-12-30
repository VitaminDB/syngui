/* === Section cards & labels === */

.section-card {
    background: var(--bg-surface);
    border-radius: 12px;
    padding: 20px;
    box-shadow: 0 4px 16px var(--shadow-color);
}

.section-title {
    color: var(--text);
    font-size: 18px;
}

.label {
    color: var(--text-subtle);
    font-size: 13px;
}

.text-primary {
    color: var(--text);
}

.text-white {
    color: #ffffff;
}

/* Цветные бейджи */
.badge-red { background: var(--error); }
.badge-blue { background: var(--accent); }
.badge-amber { background: var(--warning); }
.badge-green { background: var(--success); }

/* Плитки-карточки мягких цветов темы */
.section-card.tile-blue { background: var(--blue-muted); }
.section-card.tile-green { background: var(--green-muted); }
.section-card.tile-pink { background: var(--purple-muted); }

/* Панели SplitView: текст не прижат к углу */
.split-pane-demo { padding: 12px 14px; }

/* Подпись по центру цветного квадрата */
.demo-swatch { justify-content: center; align-items: center; }

/* Подложки демо из темы: нейтральная, рамка и мягкие оттенки палитры */
.mp-line { border-color: var(--border); }
.tint-blue { background-color: var(--blue-muted); }
.tint-green { background-color: var(--green-muted); }
.tint-amber { background-color: var(--amber-muted); }
.tint-pink { background-color: var(--purple-muted); }

/* Диалог через Portal: ширину задаёт содержимое */
.portal-dialog { width: 460px; }
