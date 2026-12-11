from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..models.layer import Layer
from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="SettingKeyView")



@_attrs_define
class SettingKeyView:
    """ One key the store takes, as the page draws it.

        Attributes:
            key (str): The key within its service, as its file writes it.
            description (str):
            scope (str): `platform`, `service` or `node`.
            layers (list[Layer]): The layers it may be set at.
            apply (str): `live` or `restart`.
            secret (bool): Kept sealed, shown as set or not, never returned.
            kind (str): The value's shape in words: `integer`, `string or none`, …
            collection (bool): A list or table of tables, set whole.
            lifeline (bool): One of the admin's own listener and access keys (§2.8): a change
                needs the value typed back in `confirm` (a removal, the key).
            schema (Any): Its JSON Schema, with `$ref`s into the service's `defs`.
            for_new (None | str | Unset): A live setting applied to what starts after the change, and what:
                `calls`, `connections`, `requests`, `rooms`, `records` or `passes`.
                None when applied at once (`docs/LIVE_SETTINGS.md` §2).
            restart_reason (None | str | Unset): Why it takes a restart.
            restart_because (None | str | Unset): Which of the closed list of reasons it is (`docs/LIVE_SETTINGS.md`
                §3.1): `socket`, `pool`, `directory`, `device`, `lifeline`,
                `counting`, `store`, or `not_yet_live`.
            format_ (None | str | Unset):
            default (Any | Unset): The code's default (never a secret's).
            stored_as (None | str | Unset): The platform setting it is, when that is shared and named otherwise
                (§2.10): set at the platform under this name.
     """

    key: str
    description: str
    scope: str
    layers: list[Layer]
    apply: str
    secret: bool
    kind: str
    collection: bool
    lifeline: bool
    schema: Any
    for_new: None | str | Unset = UNSET
    restart_reason: None | str | Unset = UNSET
    restart_because: None | str | Unset = UNSET
    format_: None | str | Unset = UNSET
    default: Any | Unset = UNSET
    stored_as: None | str | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        key = self.key

        description = self.description

        scope = self.scope

        layers = []
        for layers_item_data in self.layers:
            layers_item = layers_item_data.value
            layers.append(layers_item)



        apply = self.apply

        secret = self.secret

        kind = self.kind

        collection = self.collection

        lifeline = self.lifeline

        schema = self.schema

        for_new: None | str | Unset
        if isinstance(self.for_new, Unset):
            for_new = UNSET
        else:
            for_new = self.for_new

        restart_reason: None | str | Unset
        if isinstance(self.restart_reason, Unset):
            restart_reason = UNSET
        else:
            restart_reason = self.restart_reason

        restart_because: None | str | Unset
        if isinstance(self.restart_because, Unset):
            restart_because = UNSET
        else:
            restart_because = self.restart_because

        format_: None | str | Unset
        if isinstance(self.format_, Unset):
            format_ = UNSET
        else:
            format_ = self.format_

        default = self.default

        stored_as: None | str | Unset
        if isinstance(self.stored_as, Unset):
            stored_as = UNSET
        else:
            stored_as = self.stored_as


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "key": key,
            "description": description,
            "scope": scope,
            "layers": layers,
            "apply": apply,
            "secret": secret,
            "kind": kind,
            "collection": collection,
            "lifeline": lifeline,
            "schema": schema,
        })
        if for_new is not UNSET:
            field_dict["for_new"] = for_new
        if restart_reason is not UNSET:
            field_dict["restart_reason"] = restart_reason
        if restart_because is not UNSET:
            field_dict["restart_because"] = restart_because
        if format_ is not UNSET:
            field_dict["format"] = format_
        if default is not UNSET:
            field_dict["default"] = default
        if stored_as is not UNSET:
            field_dict["stored_as"] = stored_as

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        key = d.pop("key")

        description = d.pop("description")

        scope = d.pop("scope")

        layers = []
        _layers = d.pop("layers")
        for layers_item_data in (_layers):
            layers_item = Layer(layers_item_data)



            layers.append(layers_item)


        apply = d.pop("apply")

        secret = d.pop("secret")

        kind = d.pop("kind")

        collection = d.pop("collection")

        lifeline = d.pop("lifeline")

        schema = d.pop("schema")

        def _parse_for_new(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        for_new = _parse_for_new(d.pop("for_new", UNSET))


        def _parse_restart_reason(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        restart_reason = _parse_restart_reason(d.pop("restart_reason", UNSET))


        def _parse_restart_because(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        restart_because = _parse_restart_because(d.pop("restart_because", UNSET))


        def _parse_format_(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        format_ = _parse_format_(d.pop("format", UNSET))


        default = d.pop("default", UNSET)

        def _parse_stored_as(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        stored_as = _parse_stored_as(d.pop("stored_as", UNSET))


        setting_key_view = cls(
            key=key,
            description=description,
            scope=scope,
            layers=layers,
            apply=apply,
            secret=secret,
            kind=kind,
            collection=collection,
            lifeline=lifeline,
            schema=schema,
            for_new=for_new,
            restart_reason=restart_reason,
            restart_because=restart_because,
            format_=format_,
            default=default,
            stored_as=stored_as,
        )


        setting_key_view.additional_properties = d
        return setting_key_view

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
