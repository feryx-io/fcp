from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from typing import cast






T = TypeVar("T", bound="NodeRestartView")



@_attrs_define
class NodeRestartView:
    """ A restart asked for.

        Attributes:
            node (str):
            kind (str):
            pending_restart (list[str]): The keys waiting for it, as its beacon last said.
            status (str): `requested`: its beacon takes the request within seconds, drains,
                exits and is started again by its supervisor.
     """

    node: str
    kind: str
    pending_restart: list[str]
    status: str
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        node = self.node

        kind = self.kind

        pending_restart = self.pending_restart



        status = self.status


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "node": node,
            "kind": kind,
            "pending_restart": pending_restart,
            "status": status,
        })

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        node = d.pop("node")

        kind = d.pop("kind")

        pending_restart = cast(list[str], d.pop("pending_restart"))


        status = d.pop("status")

        node_restart_view = cls(
            node=node,
            kind=kind,
            pending_restart=pending_restart,
            status=status,
        )


        node_restart_view.additional_properties = d
        return node_restart_view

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
