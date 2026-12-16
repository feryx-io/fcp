from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="CertificateInfo")



@_attrs_define
class CertificateInfo:
    """ A certificate a process presents or signs with (`docs/SNMP.md` §2.4).

        Attributes:
            name (str): What holds it: the TLS identity's name (`sip-tls`, `http`, `link`,
                …) or `stir-shaken`.
            subject (str): Its subject, as `CN=…, O=…`.
            not_after (int): Its `notAfter`, Unix seconds.
            path (None | str | Unset): The file it came from.
     """

    name: str
    subject: str
    not_after: int
    path: None | str | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        name = self.name

        subject = self.subject

        not_after = self.not_after

        path: None | str | Unset
        if isinstance(self.path, Unset):
            path = UNSET
        else:
            path = self.path


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "name": name,
            "subject": subject,
            "not_after": not_after,
        })
        if path is not UNSET:
            field_dict["path"] = path

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        name = d.pop("name")

        subject = d.pop("subject")

        not_after = d.pop("not_after")

        def _parse_path(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        path = _parse_path(d.pop("path", UNSET))


        certificate_info = cls(
            name=name,
            subject=subject,
            not_after=not_after,
            path=path,
        )


        certificate_info.additional_properties = d
        return certificate_info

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
