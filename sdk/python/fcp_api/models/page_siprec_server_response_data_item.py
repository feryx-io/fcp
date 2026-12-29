from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..models.siprec_srtp import SiprecSrtp
from typing import cast
import datetime






T = TypeVar("T", bound="PageSiprecServerResponseDataItem")



@_attrs_define
class PageSiprecServerResponseDataItem:
    """ A recording server as the API shows it.

        Attributes:
            id (str):
            name (str):
            uri (str): `sip:` or `sips:`.
            enabled (bool):
            priority (int): Lower is tried first.
            required (bool): A call recorded to SIPREC ends when no server takes it.
            srtp (SiprecSrtp): SRTP to a recording server (`docs/SIPREC.md` §2.2, Q6).
            created_at (datetime.datetime):
            updated_at (datetime.datetime):
     """

    id: str
    name: str
    uri: str
    enabled: bool
    priority: int
    required: bool
    srtp: SiprecSrtp
    created_at: datetime.datetime
    updated_at: datetime.datetime
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        id = self.id

        name = self.name

        uri = self.uri

        enabled = self.enabled

        priority = self.priority

        required = self.required

        srtp = self.srtp.value

        created_at = self.created_at.isoformat()

        updated_at = self.updated_at.isoformat()


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "id": id,
            "name": name,
            "uri": uri,
            "enabled": enabled,
            "priority": priority,
            "required": required,
            "srtp": srtp,
            "created_at": created_at,
            "updated_at": updated_at,
        })

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        id = d.pop("id")

        name = d.pop("name")

        uri = d.pop("uri")

        enabled = d.pop("enabled")

        priority = d.pop("priority")

        required = d.pop("required")

        srtp = SiprecSrtp(d.pop("srtp"))




        created_at = datetime.datetime.fromisoformat(d.pop("created_at"))




        updated_at = datetime.datetime.fromisoformat(d.pop("updated_at"))




        page_siprec_server_response_data_item = cls(
            id=id,
            name=name,
            uri=uri,
            enabled=enabled,
            priority=priority,
            required=required,
            srtp=srtp,
            created_at=created_at,
            updated_at=updated_at,
        )


        page_siprec_server_response_data_item.additional_properties = d
        return page_siprec_server_response_data_item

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
