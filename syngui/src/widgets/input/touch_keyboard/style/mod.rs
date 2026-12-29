pub const DEFAULT_MSS: &str = r#"
.tkb-root {
    width: 100%;
    background-color: var(--tkb-bg, #11141B);
    border-top-width: 1px;
    border-top-color: var(--tkb-border, #252B37);
    padding: 6px 4px 8px 4px;
}

.tkb-key {
    flex-grow: 1;
    border-radius: 7px;
    background-color: var(--tkb-key-bg, #1D222D);
    border-width: 1px;
    border-color: var(--tkb-key-border, #2B3242);
}

.tkb-key:active {
    background-color: var(--tkb-accent, #4F8CFF);
}

.tkb-fill {
    flex-grow: 1;
}

.tkb-spacer {
    flex-grow: 1;
    background-color: transparent;
}

.tkb-label {
    font-size: 19px;
    color: var(--tkb-fg, #E6EAF2);
    text-box-edge: text;
}

.tkb-icon {
    icon-size: 20px;
    icon-color: var(--tkb-fg, #E6EAF2);
    font-size: 20px;
    color: var(--tkb-fg, #E6EAF2);
}

.tkb-special {
    background-color: var(--tkb-key-special, #161A23);
}

.tkb-special .tkb-label {
    font-size: 15px;
    text-box-edge: ink;
}

.tkb-fn {
    background-color: var(--tkb-key-fn, #161A23);
}

.tkb-fn .tkb-label {
    font-size: 13px;
    color: var(--tkb-fn-fg, #C7D0E0);
    text-box-edge: ink;
}

.tkb-fn .tkb-icon {
    icon-size: 17px;
    icon-color: var(--tkb-fn-fg, #C7D0E0);
}

.tkb-f .tkb-label {
    font-size: 12px;
}

.tkb-bar {
    background-color: transparent;
}

.tkb-fn-panel {
    background-color: var(--tkb-fn-bg, #0D1016);
    border-radius: 10px;
    border-width: 1px;
    border-color: var(--tkb-border, #252B37);
}

.tkb-float {
    border-radius: 14px;
    border-width: 1px;
    border-color: var(--tkb-border, #252B37);
    box-shadow: 0 8px 28px #00000080;
}

.tkb-float .tkb-root {
    border-radius: 0 0 14px 14px;
    border-top-width: 0px;
}

.tkb-grip {
    background-color: var(--tkb-bg, #11141B);
    border-radius: 14px 14px 0 0;
}

.tkb-grip-pill {
    width: 56px;
    height: 5px;
    border-radius: 3px;
    background-color: var(--tkb-muted, #7A8499);
}

.tkb-grip-btn {
    border-radius: 14px;
    background-color: var(--tkb-key-bg, #1E2433);
}

.tkb-grip-icon {
    icon-size: 16px;
    icon-color: var(--tkb-fg, #E6EAF2);
}

.tkb-active {
    background-color: var(--tkb-accent, #4F8CFF);
}

.tkb-active .tkb-label {
    color: #FFFFFF;
}

.tkb-active .tkb-icon {
    icon-color: #FFFFFF;
}

.tkb-lock {
    border-width: 2px;
    border-color: var(--tkb-fg, #E6EAF2);
}

.tkb-hint {
    font-size: 10px;
    color: var(--tkb-muted, #7A8499);
    text-box-edge: ink;
}

.tkb-active .tkb-hint {
    color: #FFFFFF;
}

.tkb-pop {
    border-radius: 10px;
    background-color: var(--tkb-pop-bg, #232A38);
    border-width: 1px;
    border-color: var(--tkb-accent, #4F8CFF);
    box-shadow: 0 4px 14px #00000088;
}

.tkb-pop-label {
    font-size: 26px;
    color: var(--tkb-fg, #E6EAF2);
    text-box-edge: text;
}

.tkb-alt {
    border-radius: 8px;
}

.tkb-alt-label {
    font-size: 21px;
    color: var(--tkb-fg, #E6EAF2);
    text-box-edge: text;
}

.tkb-alt-sel {
    background-color: var(--tkb-accent, #4F8CFF);
}

.tkb-alt-sel .tkb-alt-label {
    color: #FFFFFF;
}
"#;
