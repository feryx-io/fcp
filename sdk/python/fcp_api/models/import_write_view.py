from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..models.layer import Layer
from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="ImportWriteView")



@_attrs_define
class ImportWriteView:
    """ A value an import writes (or, dry, would write).

        Attributes:
            layer (Layer): Where a value is set, from lowest to highest.
            target (str):
            service (str):
            key (str):
            secret (bool): Sealed: its value is never shown.
            source (str): Where it was read.
            value (Any | Unset): The value; none for a secret.
            reference (None | str | Unset): A secret given as a secret-manager reference.
     """

    layer: Layer
    target: str
    service: str
    key: str
    secret: bool
    source: str
    value: Any | Unset = UNSET
    reference: None | str | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        layer = self.layer.value

        target = self.target

        service = self.service

        key = self.key

        secret = self.secret

        source = self.source

        value = self.value

        reference: None | str | Unset
        if isinstance(self.reference, Unset):
            reference = UNSET
        else:
            reference = self.reference


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "layer": layer,
            "target": target,
            "service": service,
            "key": key,
            "secret": secret,
            "source": source,
        })
        if value is not UNSET:
            field_dict["value"] = value
        if reference is not UNSET:
            field_dict["reference"] = reference

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        layer = Layer(d.pop("layer"))




        target = d.pop("target")

        service = d.pop("service")

        key = d.pop("key")

        secret = d.pop("secret")

        source = d.pop("source")

        value = d.pop("value", UNSET)

        def _parse_reference(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        reference = _parse_reference(d.pop("reference", UNSET))


        import_write_view = cls(
            layer=layer,
            target=target,
            service=service,
            key=key,
            secret=secret,
            source=source,
            value=value,
            reference=reference,
        )


        import_write_view.additional_properties = d
        return import_write_view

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
