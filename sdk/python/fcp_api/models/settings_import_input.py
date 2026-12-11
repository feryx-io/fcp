from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="SettingsImportInput")



@_attrs_define
class SettingsImportInput:
    """ An import.

        Attributes:
            from_ (None | str | Unset): `document`, the only source (the default). `config_settings`, the
                store before this one, is no longer read again (v0.25.782): the
                admin imported it once at its first start on it.
            toml (None | str | Unset): The TOML: a service's file (with `kind`, and its `node` when it is
                one node's), or an export.
            kind (None | str | Unset):
            node (None | str | Unset):
            dry_run (bool | Unset): Say what it would do, saving nothing.
            confirm_lifelines (bool | Unset): Write the admin's own listener and access (§2.8) too.
     """

    from_: None | str | Unset = UNSET
    toml: None | str | Unset = UNSET
    kind: None | str | Unset = UNSET
    node: None | str | Unset = UNSET
    dry_run: bool | Unset = UNSET
    confirm_lifelines: bool | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        from_: None | str | Unset
        if isinstance(self.from_, Unset):
            from_ = UNSET
        else:
            from_ = self.from_

        toml: None | str | Unset
        if isinstance(self.toml, Unset):
            toml = UNSET
        else:
            toml = self.toml

        kind: None | str | Unset
        if isinstance(self.kind, Unset):
            kind = UNSET
        else:
            kind = self.kind

        node: None | str | Unset
        if isinstance(self.node, Unset):
            node = UNSET
        else:
            node = self.node

        dry_run = self.dry_run

        confirm_lifelines = self.confirm_lifelines


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
        })
        if from_ is not UNSET:
            field_dict["from"] = from_
        if toml is not UNSET:
            field_dict["toml"] = toml
        if kind is not UNSET:
            field_dict["kind"] = kind
        if node is not UNSET:
            field_dict["node"] = node
        if dry_run is not UNSET:
            field_dict["dry_run"] = dry_run
        if confirm_lifelines is not UNSET:
            field_dict["confirm_lifelines"] = confirm_lifelines

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        def _parse_from_(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        from_ = _parse_from_(d.pop("from", UNSET))


        def _parse_toml(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        toml = _parse_toml(d.pop("toml", UNSET))


        def _parse_kind(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        kind = _parse_kind(d.pop("kind", UNSET))


        def _parse_node(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        node = _parse_node(d.pop("node", UNSET))


        dry_run = d.pop("dry_run", UNSET)

        confirm_lifelines = d.pop("confirm_lifelines", UNSET)

        settings_import_input = cls(
            from_=from_,
            toml=toml,
            kind=kind,
            node=node,
            dry_run=dry_run,
            confirm_lifelines=confirm_lifelines,
        )


        settings_import_input.additional_properties = d
        return settings_import_input

    @property
    def additional_keys(self) -> list[str]:
        return list(self.additional_properties.keys())

    def __getitem__(self, key: str) -> Any:
        return self.additional_properties[key]

    def __setitem__(self, key: str, value: Any) -> None:
        self.additional_properties[key] = value

    def __delitem__(self, key: str) -> None:
        del self.additional_properties[key]

    def __contains__(self, key: str) -> bool:
        return key in self.additional_properties
