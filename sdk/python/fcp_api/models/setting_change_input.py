from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..models.layer import Layer
from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="SettingChangeInput")



@_attrs_define
class SettingChangeInput:
    """ One key to set or remove.

        Attributes:
            layer (Layer): Where a value is set, from lowest to highest.
            key (str):
            target (None | str | Unset): A node's id, for the node layer; ignored otherwise.
            service (None | str | Unset): The kind, for the service and node layers (for a node the admin
                has seen, or one with values already, it may be left out).
            value (Any | Unset): The value (`null` is a value: an optional setting left unset). For
                a secret, the secret itself: sealed, never returned.
            reference (None | str | Unset): A secret given as a secret-manager reference (`gcp-sm://…`,
                `aws-sm://…`) instead of a value.
            remove (bool | Unset): Remove the key at this layer: back to the layer below.
            confirm (Any | Unset): The value typed back, for the admin's own listener and access
                (§2.8); for a removal, the key.
     """

    layer: Layer
    key: str
    target: None | str | Unset = UNSET
    service: None | str | Unset = UNSET
    value: Any | Unset = UNSET
    reference: None | str | Unset = UNSET
    remove: bool | Unset = UNSET
    confirm: Any | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        layer = self.layer.value

        key = self.key

        target: None | str | Unset
        if isinstance(self.target, Unset):
            target = UNSET
        else:
            target = self.target

        service: None | str | Unset
        if isinstance(self.service, Unset):
            service = UNSET
        else:
            service = self.service

        value = self.value

        reference: None | str | Unset
        if isinstance(self.reference, Unset):
            reference = UNSET
        else:
            reference = self.reference

        remove = self.remove

        confirm = self.confirm


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "layer": layer,
            "key": key,
        })
        if target is not UNSET:
            field_dict["target"] = target
        if service is not UNSET:
            field_dict["service"] = service
        if value is not UNSET:
            field_dict["value"] = value
        if reference is not UNSET:
            field_dict["reference"] = reference
        if remove is not UNSET:
            field_dict["remove"] = remove
        if confirm is not UNSET:
            field_dict["confirm"] = confirm

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        layer = Layer(d.pop("layer"))




        key = d.pop("key")

        def _parse_target(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        target = _parse_target(d.pop("target", UNSET))


        def _parse_service(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        service = _parse_service(d.pop("service", UNSET))


        value = d.pop("value", UNSET)

        def _parse_reference(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        reference = _parse_reference(d.pop("reference", UNSET))


        remove = d.pop("remove", UNSET)

        confirm = d.pop("confirm", UNSET)

        setting_change_input = cls(
            layer=layer,
            key=key,
            target=target,
            service=service,
            value=value,
            reference=reference,
            remove=remove,
            confirm=confirm,
        )


        setting_change_input.additional_properties = d
        return setting_change_input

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
