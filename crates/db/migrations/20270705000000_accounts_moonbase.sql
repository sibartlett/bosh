-- Only these two switches can cross devices. NULL inherits a value.
CREATE TABLE moonbase_settings (
    profile_id BLOB PRIMARY KEY REFERENCES profiles (id) ON DELETE CASCADE,
    updated INTEGER NOT NULL,
    global_clock INTEGER CHECK (global_clock IN (0, 1)),
    global_autoplay INTEGER CHECK (global_autoplay IN (0, 1)),
    desktop_clock INTEGER CHECK (desktop_clock IN (0, 1)),
    desktop_autoplay INTEGER CHECK (desktop_autoplay IN (0, 1)),
    mobile_clock INTEGER CHECK (mobile_clock IN (0, 1)),
    mobile_autoplay INTEGER CHECK (mobile_autoplay IN (0, 1)),
    tv_clock INTEGER CHECK (tv_clock IN (0, 1)),
    tv_autoplay INTEGER CHECK (tv_autoplay IN (0, 1))
) STRICT, WITHOUT ROWID;
