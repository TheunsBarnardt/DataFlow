#![allow(dead_code, unused_imports)]

mod alert;
mod avatar;
mod badge;
mod button;
mod card;
mod charts;
mod checkbox;
mod code_editor;
mod code_textarea;
mod confirm_delete_dialog;
mod credential_validation;
mod dialog;
mod data_table;
mod empty;
mod input;
mod input_phone;
mod item;
mod label;
mod page_loader;
mod resizable;
mod select;
mod separator;
mod skeleton;
mod switch;
mod table;
mod tabs;
mod textarea;

pub use alert::{Alert, AlertDescription, AlertTitle, AlertVariant};
pub use avatar::{Avatar, AvatarFallback, AvatarSize};
pub use badge::{Badge, BadgeVariant};
pub use button::{Button, ButtonSize, ButtonVariant};
pub use card::{
    Card, CardAction, CardContent, CardDescription, CardFooter, CardHeader, CardSize, CardTitle,
};
pub use charts::{AreaChart, ChartCurve, SvgAreaChart};
pub use checkbox::Checkbox;
pub use code_editor::CodeEditor;
pub use code_textarea::CodeTextarea;
pub use confirm_delete_dialog::ConfirmDeleteDialog;
pub use credential_validation::{
    ConfirmPasswordHint, EmailValidationHint, PasswordRequirementsChecklist,
};
pub use dialog::{
    Dialog, DialogAction, DialogBody, DialogClose, DialogContent, DialogDescription, DialogFooter,
    DialogHeader, DialogTitle,
};
pub use data_table::{
    DataTable, DataTableBody, DataTableCaption, DataTableCell, DataTableFooter, DataTableHead,
    DataTableHeader, DataTableRow, DataTableWrapper,
};
pub use empty::{
    Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle,
};
pub use input::Input;
pub use input_phone::{parse_phone_number, Country, InputPhone, PhoneNumber};
pub use item::{
    Item, ItemActions, ItemContent, ItemDescription, ItemFooter, ItemGroup, ItemHeader, ItemMedia,
    ItemMediaVariant, ItemSeparator, ItemSize, ItemTitle, ItemVariant,
};
pub use label::Label;
pub use page_loader::PageLoader;
pub use resizable::{ResizableHandle, ResizableOrientation, ResizablePanel, ResizablePanelGroup};
pub use select::{Select, SelectOption};
pub use separator::{Separator, SeparatorOrientation};
pub use skeleton::Skeleton;
pub use switch::Switch;
pub use table::{
    Table, TableBody, TableCaption, TableCell, TableFooter, TableHead, TableHeader, TableRow,
    TableWrapper,
};
pub use tabs::{Tabs, TabsContent, TabsList, TabsOrientation, TabsTrigger, TabsVariant};
pub use textarea::Textarea;
